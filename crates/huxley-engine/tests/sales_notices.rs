//! The built-in Sales notifications pack (sc-333): a sales task's owner is
//! told when someone else gives it to them, and a quote's owner when the
//! client answers it.

use huxley_core::{Actor, RequestContext, Via};
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::Engine;
use huxley_sales::activities::{self, ActivityInput};
use huxley_sales::quotes::{self, DecidedVia, DecisionInput, Quote, QuoteInput};
use serde_json::json;
use uuid::Uuid;

mod support;

const TASK: &str =
    include_str!("../../huxley-packs/builtin/sales-notifications/workflows/notify-task.yaml");
const DECIDED: &str = include_str!(
    "../../huxley-packs/builtin/sales-notifications/workflows/notify-quote-decided.yaml"
);

async fn person(pools: &TestPools, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(format!("{}@example.com", id.simple()))
        .bind(name)
        .execute(&pools.owner)
        .await
        .unwrap();
    id
}

fn as_user(user: Uuid) -> RequestContext {
    RequestContext {
        actor: Actor::User(user),
        ..RequestContext::system(Via::Api)
    }
}

/// Sales on, a client, and a draft quote for it owned by `owner`.
async fn world(owner: &str) -> Option<(IsolatedDb, Engine, Uuid, Uuid, Quote)> {
    let db = isolated("sales_notices").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let engine = Engine::new(pools.app.clone(), crypto);
    let system = RequestContext::system(Via::System);
    let owner = person(&pools, owner).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "contracts", "sales"] {
        huxley_modules::set_enabled(&mut tx, &system, module, true, false)
            .await
            .unwrap();
    }
    let client = huxley_orgs::create(&mut tx, &system, root, huxley_orgs::OrgKind::Client, "Acme")
        .await
        .unwrap()
        .id;
    let quote = QuoteInput {
        owner_id: Some(owner),
        lines: vec![
            serde_json::from_value(
                json!({ "name": "Laptop", "quantity": 1, "unitCost": "500", "unitPrice": "900" }),
            )
            .unwrap(),
        ],
        ..serde_json::from_value(json!({ "title": "Laptops" })).unwrap()
    };
    let q = quotes::create(&mut tx, &system, client, &quote)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Some((db, engine, client, owner, q))
}

#[tokio::test]
async fn a_task_is_told_to_whoever_is_given_it() {
    let Some((db, engine, client, sam, q)) = world("Sam").await else {
        return;
    };
    let pools = db.pools.clone();
    let (rita, max) = (person(&pools, "Rita").await, person(&pools, "Max").await);

    // Sam gives Rita a task: she's told.
    let task: ActivityInput = serde_json::from_value(json!({
        "kind": "task", "subject": "Call them back", "quoteId": q.id, "ownerId": rita
    }))
    .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let a = activities::create(&mut tx, &as_user(sam), client, &task)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(support::on_latest_event(&engine, &pools.owner, client, TASK, a.id).await);
    let told = support::told(&pools.owner, rita).await;
    assert_eq!(
        told,
        [(
            "sales.task".to_owned(),
            "New task: Call them back".to_owned(),
            "On a deal.".to_owned(),
            Some("/sales/activities".to_owned())
        )]
    );

    // Max takes it on himself: nobody is told.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mine = ActivityInput {
        owner_id: Some(max),
        ..task.clone()
    };
    activities::update(&mut tx, &as_user(max), a.id, &mine)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(support::on_latest_event(&engine, &pools.owner, client, TASK, a.id).await);
    assert_eq!(support::told(&pools.owner, max).await.len(), 0);
    // A change that isn't a new owner doesn't start it.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let renamed = ActivityInput {
        subject: "Call them back today".into(),
        ..mine
    };
    activities::update(&mut tx, &as_user(sam), a.id, &renamed)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(!support::on_latest_event(&engine, &pools.owner, client, TASK, a.id).await);
}

#[tokio::test]
async fn a_quotes_owner_hears_the_clients_answer() {
    let Some((db, engine, client, sam, q)) = world("Sam").await else {
        return;
    };
    let pools = db.pools.clone();
    let system = RequestContext::system(Via::System);
    // The client declines the quote in the portal: Sam hears, with why.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let sent = quotes::send(&mut tx, &system, q.id, q.version, false)
        .await
        .unwrap();
    quotes::decide_via(
        &mut tx,
        &system,
        q.id,
        DecidedVia::Portal,
        &DecisionInput {
            accept: false,
            name: "Ada Client".into(),
            reason: Some("Too dear".into()),
            options: Vec::new(),
            version: sent.version,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(support::on_latest_event(&engine, &pools.owner, client, DECIDED, q.id).await);
    let told = support::told(&pools.owner, sam).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, "quote.decided");
    assert_eq!(
        told[0].1,
        format!("Q-{} Laptops was declined by Ada Client", q.number)
    );
    assert_eq!(told[0].2, "In the portal. Why: Too dear");
    assert_eq!(told[0].3, Some(format!("/sales/quotes/{}", q.id)));
}
