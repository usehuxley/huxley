//! Client health against a real PostgreSQL: a decline is announced once,
//! when it starts, not again each day it lasts.

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use time::Duration;
use uuid::Uuid;

#[tokio::test]
async fn a_decline_is_announced_once() {
    let Some(db) = isolated("cx_health").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let client = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client', $3, '')",
    )
    .bind(client)
    .bind(root)
    .bind(unique("Acme"))
    .execute(&pools.owner)
    .await
    .unwrap();
    let today = time::OffsetDateTime::now_utc().date();
    // Its only factor with data: an agreement ending soon without renewing
    // (40). A week before, it scored 100.
    sqlx::query(
        "INSERT INTO contract_agreements (id, org_id, name, kind, status, starts_on, ends_on) \
         VALUES ($1, $2, 'Support', 'time_materials', 'active', $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(client)
    .bind(today - Duration::days(300))
    .bind(today + Duration::days(40))
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cx_health (org_id, computed_on, score, factors, reasons) VALUES ($1, $2, 100, '[]', '[]')",
    )
    .bind(client)
    .bind(today - Duration::days(9))
    .execute(&pools.owner)
    .await
    .unwrap();

    let ctx = RequestContext::system(Via::System);
    let announced = async |day: time::Date| -> usize {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let computed = huxley_cx::health::compute(&mut tx, &ctx, client, day)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        computed.declining.len()
    };
    let events = async || -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM events_outbox WHERE event_type = 'client.health_declining' AND subject_id = $1",
        )
        .bind(client)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
    };
    // The decline starts: announced. Computed again the same day, or the
    // next days while it lasts: not again.
    assert_eq!(announced(today - Duration::days(2)).await, 1);
    assert_eq!(announced(today - Duration::days(2)).await, 0);
    assert_eq!(announced(today - Duration::days(1)).await, 0);
    assert_eq!(events().await, 1);
    // Back to normal (the week before is the low score now), then a new
    // drop: a new decline, announced.
    assert_eq!(announced(today + Duration::days(6)).await, 0);
    sqlx::query("UPDATE cx_health SET score = 100 WHERE org_id = $1 AND computed_on = $2")
        .bind(client)
        .bind(today - Duration::days(1))
        .execute(&pools.owner)
        .await
        .unwrap();
    assert_eq!(announced(today + Duration::days(7)).await, 1);
    assert_eq!(events().await, 2);
}
