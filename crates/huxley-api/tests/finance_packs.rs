//! sc-197: the built-in packs Billing and Expenses rely on are installed
//! at the top organization, triggers on, once their module is on; once
//! only, so one taken away again stays away (and shows as not set up).

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use uuid::Uuid;

#[tokio::test]
async fn finance_packs_are_installed_once_when_their_module_is_on() {
    let Some(db) = isolated("finpacks").await else {
        return;
    };
    let pools = &db.pools;
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();

    // Nothing on: nothing installed.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let installed = huxley_api::finance_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(installed, [] as [&str; 0]);
    huxley_modules::set_enabled(&mut tx, &ctx, "billing", true, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // Billing on: invoice review, active.
    huxley_api::finance_packs::ensure(&pools.app).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let status = huxley_api::finance_packs::status(&mut tx, "billing")
        .await
        .unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].key, "huxley/invoice-review");
    assert!(status[0].active, "{status:?}");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'pack.auto_installed' AND org_id = $1",
    )
    .bind(root)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(audited, 1);
    // Expenses isn't on: its packs aren't there.
    let expenses = huxley_api::finance_packs::status(&mut tx, "expenses")
        .await
        .unwrap();
    assert!(expenses.iter().all(|p| !p.active));

    // Its workflow archived: not active, and not installed again.
    let workflow: Uuid = sqlx::query_scalar(
        "SELECT (items->'workflows'->>'review-invoice')::uuid FROM pack_installs \
          WHERE org_id = $1 AND pack_key = 'huxley/invoice-review'",
    )
    .bind(root)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE workflows SET status = 'archived' WHERE id = $1")
        .bind(workflow)
        .execute(&mut *tx)
        .await
        .unwrap();
    let again = huxley_api::finance_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(again, [] as [&str; 0]);
    let status = huxley_api::finance_packs::status(&mut tx, "billing")
        .await
        .unwrap();
    assert!(!status[0].active);
    // Installed again from the Billing page: archived no longer, active.
    huxley_api::finance_packs::install_at_root(&mut tx, &ctx, &expr, "huxley/invoice-review")
        .await
        .unwrap();
    let status = huxley_api::finance_packs::status(&mut tx, "billing")
        .await
        .unwrap();
    assert!(status[0].active, "{status:?}");

    // Expenses on: both of its packs, once.
    huxley_modules::set_enabled(&mut tx, &ctx, "expenses", true, true)
        .await
        .unwrap();
    let installed = huxley_api::finance_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(
        installed,
        ["huxley/expense-approval", "huxley/receipt-reading"]
    );
    assert_eq!(
        huxley_api::finance_packs::ensure_in(&mut tx, &expr)
            .await
            .unwrap(),
        [] as [&str; 0]
    );
    let expenses = huxley_api::finance_packs::status(&mut tx, "expenses")
        .await
        .unwrap();
    assert!(expenses.iter().all(|p| p.active), "{expenses:?}");
    tx.commit().await.unwrap();
}
