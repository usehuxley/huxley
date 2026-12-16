//! Picklists against a real PostgreSQL. The test rolls back: lists are
//! instance-wide.

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_entity::EntityError;
use huxley_entity::picklists::{self, PicklistEntryInput, PicklistOrder, SALES_SOURCES};

fn ctx() -> RequestContext {
    RequestContext::system(Via::System)
}

fn input(name: &str) -> PicklistEntryInput {
    PicklistEntryInput { name: name.into() }
}

#[tokio::test]
async fn entries_are_kept_in_order_and_renames_reach_the_records() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let list = picklists::list(SALES_SOURCES).unwrap();
    assert!(matches!(
        picklists::list("nope"),
        Err(EntityError::NotFound)
    ));

    // The migration's starting choices are there.
    let start = picklists::entries(&mut tx, list).await.unwrap();
    assert!(start.iter().any(|e| e.name == "Referral"));

    let name = unique("Trade show");
    let added = picklists::add(&mut tx, &ctx(), list, &input(&format!("  {name} ")))
        .await
        .unwrap();
    assert_eq!(added.name, name, "trimmed");
    let all = picklists::entries(&mut tx, list).await.unwrap();
    assert_eq!(all.last().unwrap().id, added.id, "added at the end");

    // Names are unique within a list, ignoring case.
    sqlx::query("SAVEPOINT dup")
        .execute(&mut *tx)
        .await
        .unwrap();
    let dup = picklists::add(&mut tx, &ctx(), list, &input(&name.to_uppercase())).await;
    assert!(matches!(dup, Err(EntityError::Invalid { .. })), "{dup:?}");
    sqlx::query("ROLLBACK TO SAVEPOINT dup")
        .execute(&mut *tx)
        .await
        .unwrap();
    // And no longer than the records' column takes.
    let long = picklists::add(&mut tx, &ctx(), list, &input(&"x".repeat(61))).await;
    assert!(matches!(long, Err(EntityError::Invalid { .. })));

    // A lead using the name follows a rename.
    let lead = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sales_leads (id, org_id, company_name, source) VALUES ($1, $2, 'Initech', $3)",
    )
    .bind(lead)
    .bind(root)
    .bind(&name)
    .execute(&mut *tx)
    .await
    .unwrap();
    let renamed = unique("Expo");
    picklists::rename(&mut tx, &ctx(), list, added.id, &input(&renamed))
        .await
        .unwrap();
    let source: String = sqlx::query_scalar("SELECT source FROM sales_leads WHERE id = $1")
        .bind(lead)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(source, renamed);

    // Reordering must name every entry.
    let mut ids: Vec<_> = picklists::entries(&mut tx, list)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .collect();
    ids.reverse();
    let short = PicklistOrder {
        ids: ids[1..].to_vec(),
    };
    assert!(
        picklists::reorder(&mut tx, &ctx(), list, &short)
            .await
            .is_err()
    );
    let after = picklists::reorder(&mut tx, &ctx(), list, &PicklistOrder { ids: ids.clone() })
        .await
        .unwrap();
    assert_eq!(after.iter().map(|e| e.id).collect::<Vec<_>>(), ids);

    // Removing an entry leaves the lead's value alone.
    picklists::remove(&mut tx, &ctx(), list, added.id)
        .await
        .unwrap();
    assert!(matches!(
        picklists::remove(&mut tx, &ctx(), list, added.id).await,
        Err(EntityError::NotFound)
    ));
    let source: String = sqlx::query_scalar("SELECT source FROM sales_leads WHERE id = $1")
        .bind(lead)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(source, renamed);

    tx.rollback().await.unwrap();
}
