//! Deletes the payloads of links whose time ran out, every minute. Links
//! are also refused the moment they expire; this makes sure the payload
//! doesn't outlive that, whether or not anyone tries the link again. The
//! same pass ends secret requests nobody answered in time, and deletes
//! answers kept too long (the settings' `keep_received_days`).

use std::time::Duration;

use huxley_core::{RequestContext, Via};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::LinkResult;

const SWEEP_EVERY: Duration = Duration::from_mins(1);
/// Links expired per pass.
const BATCH: i64 = 500;

/// Deletes the payload of every link past its time (a batch at a time),
/// auditing each. Returns how many.
pub async fn purge_expired(conn: &mut PgConnection) -> LinkResult<usize> {
    let expired: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE secret_links SET payload_sealed = NULL, expired_at = now(), expired_reason = 'time' \
          WHERE id IN (SELECT id FROM secret_links WHERE expired_at IS NULL AND expires_at <= now() \
                        ORDER BY expires_at LIMIT $1 FOR UPDATE SKIP LOCKED) \
          RETURNING id, org_id",
    )
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?;
    let ctx = RequestContext::system(Via::System);
    for (id, org_id) in &expired {
        audit::record(
            &mut *conn,
            &ctx,
            AuditRecord::new("secret_link.expired")
                .org(*org_id)
                .target("secret_link", *id)
                .details(json!({ "reason": "time" })),
        )
        .await?;
        crate::announce(
            &mut *conn,
            "secret_link.burned",
            *id,
            *org_id,
            json!({ "reason": "time" }),
        )
        .await?;
    }
    Ok(expired.len())
}

/// Runs [`purge_expired`] every minute until `shutdown`.
pub async fn run_sweeper(db: sqlx::PgPool, shutdown: tokio_util::sync::CancellationToken) {
    loop {
        let swept = async {
            let mut tx = begin_scoped(&db, &OrgScope::System).await?;
            let n = purge_expired(&mut tx).await? + crate::requests::sweep(&mut tx, BATCH).await?;
            tx.commit().await?;
            Ok::<_, crate::LinkError>(n)
        }
        .await;
        match swept {
            Ok(0) => {}
            Ok(n) => tracing::info!(
                expired = n,
                "deleted expired secret links' and requests' payloads"
            ),
            Err(e) => tracing::error!(error = %e, "secret link sweep failed"),
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(SWEEP_EVERY) => {}
        }
    }
}
