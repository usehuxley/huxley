//! sc-197, sc-333: the built-in packs a module relies on are installed at
//! the top organization, triggers on, once their module is on; once only,
//! so one taken away again stays away (and shows as not set up).

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use uuid::Uuid;

#[tokio::test]
async fn required_packs_are_installed_once_when_their_module_is_on() {
    let Some(db) = isolated("reqpacks").await else {
        return;
    };
    let pools = &db.pools;
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();

    // Nothing on: nothing installed.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let installed = huxley_api::required_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(installed, [] as [&str; 0]);
    huxley_modules::set_enabled(&mut tx, &ctx, "billing", true, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // Billing on: invoice review and credit hold notices, active (and
    // agreement renewals, for Agreements, which Billing turned on).
    huxley_api::required_packs::ensure(&pools.app).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let status = huxley_api::required_packs::status(&mut tx, "billing")
        .await
        .unwrap();
    assert_eq!(
        status.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(),
        ["huxley/invoice-review", "huxley/billing-credit-hold"]
    );
    assert!(status.iter().all(|p| p.active), "{status:?}");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'pack.auto_installed' AND org_id = $1",
    )
    .bind(root)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(audited, 3);
    // Expenses isn't on: its packs aren't there.
    let expenses = huxley_api::required_packs::status(&mut tx, "expenses")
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
    let again = huxley_api::required_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(again, [] as [&str; 0]);
    let status = huxley_api::required_packs::status(&mut tx, "billing")
        .await
        .unwrap();
    assert!(!status[0].active);
    // Installed again from the Billing page: archived no longer, active.
    huxley_api::required_packs::install_at_root(&mut tx, &ctx, &expr, "huxley/invoice-review")
        .await
        .unwrap();
    let status = huxley_api::required_packs::status(&mut tx, "billing")
        .await
        .unwrap();
    assert!(status[0].active, "{status:?}");

    // Expenses on: both of its packs, once.
    huxley_modules::set_enabled(&mut tx, &ctx, "expenses", true, true)
        .await
        .unwrap();
    let installed = huxley_api::required_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(
        installed,
        ["huxley/expense-approval", "huxley/receipt-reading"]
    );
    assert_eq!(
        huxley_api::required_packs::ensure_in(&mut tx, &expr)
            .await
            .unwrap(),
        [] as [&str; 0]
    );
    let expenses = huxley_api::required_packs::status(&mut tx, "expenses")
        .await
        .unwrap();
    assert!(expenses.iter().all(|p| p.active), "{expenses:?}");

    tx.commit().await.unwrap();
}

#[tokio::test]
async fn sales_relies_on_quote_review_and_its_notice() {
    let Some(db) = isolated("reqpacks_sales").await else {
        return;
    };
    let pools = &db.pools;
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "sales", true, true)
        .await
        .unwrap();
    let installed = huxley_api::required_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(
        installed,
        [
            "huxley/quote-review",
            "huxley/sales-notifications",
            "huxley/contract-renewals",
            "huxley/sales-fulfilment"
        ]
    );
    let sales = huxley_api::required_packs::status(&mut tx, "sales")
        .await
        .unwrap();
    assert_eq!(sales.len(), 3);
    assert!(sales.iter().all(|p| p.active), "{sales:?}");
    let workflows: Vec<String> = sqlx::query_scalar(
        "SELECT k FROM pack_installs p CROSS JOIN LATERAL jsonb_object_keys(p.items->'workflows') AS k \
          WHERE p.org_id = $1 AND p.pack_key = 'huxley/quote-review' ORDER BY k",
    )
    .bind(root)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(workflows, ["notify-quote-reviewed", "review-quote"]);
    tx.commit().await.unwrap();
}

/// sc-363: every module's packs read as set up once installed, including
/// packs that ship an optional workflow switched off (Development Git's
/// start-on-pull-request): that one doesn't count.
#[tokio::test]
async fn installed_required_packs_are_set_up_with_optional_workflows_off() {
    let Some(db) = isolated("reqpacks_all").await else {
        return;
    };
    let pools = &db.pools;
    ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for (module, _) in huxley_api::required_packs::PACKS {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, true)
            .await
            .unwrap();
    }
    huxley_api::required_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    for (module, key) in huxley_api::required_packs::PACKS {
        let status = huxley_api::required_packs::status(&mut tx, module)
            .await
            .unwrap();
        let pack = status.iter().find(|p| p.key == *key).unwrap();
        assert!(pack.active, "{module}: {pack:?}");
    }
    tx.commit().await.unwrap();
}

#[test]
fn every_required_pack_is_built_in() {
    for (_, key) in huxley_api::required_packs::PACKS {
        assert!(huxley_packs::builtin::bytes(key).is_some(), "{key}");
        assert!(huxley_api::required_packs::is_required(key));
    }
    assert!(!huxley_api::required_packs::is_required("huxley/csat"));
}

/// The version of `key` installed at the top organization, if any.
async fn installed_version(conn: &mut sqlx::PgConnection, root: Uuid, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT version FROM pack_installs WHERE org_id = $1 AND pack_key = $2")
        .bind(root)
        .bind(key)
        .fetch_optional(conn)
        .await
        .unwrap()
}

/// As if an older Huxley had installed `version` of `key`.
async fn set_installed_version(
    conn: &mut sqlx::PgConnection,
    root: Uuid,
    key: &str,
    version: &str,
) {
    sqlx::query("UPDATE pack_installs SET version = $3 WHERE org_id = $1 AND pack_key = $2")
        .bind(root)
        .bind(key)
        .bind(version)
        .execute(conn)
        .await
        .unwrap();
}

#[tokio::test]
async fn untouched_required_packs_upgrade_and_edited_ones_wait_for_review() {
    let Some(db) = isolated("reqpacks_upgrade").await else {
        return;
    };
    let pools = &db.pools;
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let key = "huxley/certification-reminders";
    let shipped = huxley_packs::Pack::read(huxley_packs::builtin::bytes(key).unwrap())
        .unwrap()
        .manifest
        .version;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "workforce", true, true)
        .await
        .unwrap();
    let installed = huxley_api::required_packs::ensure_in(&mut tx, &expr)
        .await
        .unwrap();
    assert!(installed.contains(&key), "{installed:?}");
    // Up to date: nothing to do.
    let upgraded = huxley_api::required_packs::upgrade_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(upgraded, [] as [&str; 0]);

    // As if an older Huxley had installed it: upgraded, untouched.
    set_installed_version(&mut tx, root, key, "0.9.0").await;
    let upgraded = huxley_api::required_packs::upgrade_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(upgraded, [key]);
    assert_eq!(
        installed_version(&mut tx, root, key).await,
        Some(shipped.clone())
    );
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'pack.auto_upgraded' \
            AND details->>'pack' = $1 AND details->>'from' = '0.9.0'",
    )
    .bind(key)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(audited, 1);
    let status = huxley_api::required_packs::status(&mut tx, "workforce")
        .await
        .unwrap();
    assert!(status.iter().all(|p| p.active), "{status:?}");

    // Edited here (a workflow's draft changed): left for someone to
    // review, at the older version.
    set_installed_version(&mut tx, root, key, "0.9.0").await;
    let workflow: Uuid = sqlx::query_scalar(
        "SELECT (items->'workflows'->>'certification-expiring')::uuid FROM pack_installs \
          WHERE org_id = $1 AND pack_key = $2",
    )
    .bind(root)
    .bind(key)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let detail = huxley_workflows::get(&mut tx, &expr, workflow)
        .await
        .unwrap();
    let mut document = detail.draft.clone();
    document["spec"]["inputs"]["properties"]["days"]["default"] = serde_json::json!(45);
    huxley_workflows::save_draft(
        &mut tx,
        &ctx,
        &expr,
        workflow,
        detail.summary.revision,
        document,
    )
    .await
    .unwrap();
    let upgraded = huxley_api::required_packs::upgrade_in(&mut tx, &expr)
        .await
        .unwrap();
    assert_eq!(upgraded, [] as [&str; 0]);
    assert_eq!(
        installed_version(&mut tx, root, key).await.as_deref(),
        Some("0.9.0")
    );

    // Removed: stays removed (neither upgraded nor installed again).
    sqlx::query("DELETE FROM pack_installs WHERE org_id = $1 AND pack_key = $2")
        .bind(root)
        .bind(key)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        huxley_api::required_packs::upgrade_in(&mut tx, &expr)
            .await
            .unwrap(),
        [] as [&str; 0]
    );
    assert!(
        !huxley_api::required_packs::ensure_in(&mut tx, &expr)
            .await
            .unwrap()
            .contains(&key)
    );
    assert_eq!(installed_version(&mut tx, root, key).await, None);
    tx.commit().await.unwrap();
}
