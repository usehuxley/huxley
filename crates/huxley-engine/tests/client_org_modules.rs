//! sc-362: module-gated steps check their module in system scope. Module
//! settings live on the top organization, outside a client run's scope, so
//! a check made inside the run's org-scoped transaction found the module
//! off and the step refused to run at client organizations.
//!
//! Each module-gated step runs at a client organization twice against a
//! real PostgreSQL: with every module off it must stop on
//! `module_disabled` (so the inputs reach the check), and with every module
//! on it must get past it (it may still fail, on ids that aren't there).

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// Every module-gated step, with inputs that reach its module check.
#[allow(clippy::too_many_lines)] // one entry per step
fn gated(ids: &Ids) -> Vec<(&'static str, Json)> {
    let any = Uuid::now_v7();
    vec![
        (
            "core.advisory.record_check",
            json!({ "standard": "identity.mfa-everyone", "aligned": true }),
        ),
        ("core.advisory.reviews_due", json!({})),
        (
            "core.agent.sync_inventory",
            json!({ "device_id": ids.device }),
        ),
        ("core.discovery.ingest", json!({ "hosts": [] })),
        ("core.discovery.reconcile", json!({ "scan_id": ids.scan })),
        ("core.discovery.list_devices", json!({})),
        (
            "core.discovery.approve",
            json!({ "device_ids": [ids.found] }),
        ),
        (
            "core.discovery.ignore",
            json!({ "device_ids": [ids.found] }),
        ),
        ("core.kb.draft", json!({ "title": "T", "body": "B" })),
        ("core.kb.template", json!({ "template": "t" })),
        (
            "core.time.suggest",
            json!({ "ticket_id": any, "minutes": 5 }),
        ),
        ("core.calendar.sync", json!({})),
        (
            "core.asset.set_warranty",
            json!({ "asset_id": any, "source": "manual", "ends_on": "2030-01-01" }),
        ),
        ("core.asset.expiring_warranties", json!({})),
        ("core.contract.renew", json!({ "agreement_id": any })),
        ("core.contract.update", json!({ "agreement_id": any })),
        ("core.csat.survey", json!({ "ticket": ids.ticket })),
        ("core.nps.send", json!({})),
        ("core.health.compute", json!({})),
        (
            "core.sentiment.record",
            json!({ "ticket_id": ids.ticket, "score": 1, "reason": "r" }),
        ),
        ("core.timesheet.decide", json!({ "timesheet_id": any })),
        ("core.time_off.decide", json!({ "time_off_id": any })),
        (
            "core.storefront.decide",
            json!({ "request_id": ids.request, "decision": "approved" }),
        ),
        ("core.ticket.email_reply", json!({ "note_id": any })),
        ("core.ticket.from_email", json!({ "email_id": any })),
        ("core.ticket.embed", json!({})),
        ("core.mail.fetch", json!({})),
        (
            "core.story.move",
            json!({ "story_id": ids.story, "category": "done" }),
        ),
        ("core.story.update", json!({ "story_id": ids.story })),
        ("core.ticket.dispatch", json!({ "ticket_id": ids.ticket })),
        ("core.dispatch.recommend", json!({ "ticket_id": any })),
        ("core.workforce.insights", json!({})),
        ("core.expense.read_receipt", json!({ "expense_id": any })),
        (
            "core.grc.record_test",
            json!({ "test_id": any, "passed": true }),
        ),
        ("core.grc.expiring_evidence", json!({})),
        ("core.grc.risk_reviews", json!({})),
        ("core.grc.policy_reviews", json!({})),
        ("core.grc.vendor_reviews", json!({})),
        ("core.grc.access_map_sync", json!({})),
        ("core.kb.embed", json!({})),
        (
            "core.marketing.add_to_campaign",
            json!({ "campaign_id": any }),
        ),
        (
            "core.marketing.set_member_status",
            json!({ "campaign_id": any, "contact_ids": [any], "status": "attended" }),
        ),
        ("core.marketing.process_bounce", json!({ "email_id": any })),
        (
            "core.purchase_order.decide",
            json!({ "purchase_order_id": any }),
        ),
        ("core.purchase_order.reorder", json!({})),
        ("core.secret_link.create", json!({ "text": "secret" })),
        ("core.sign.send", json!({ "template_id": any })),
        (
            "core.sign.void",
            json!({ "envelope_id": ids.envelope, "reason": "r" }),
        ),
        ("core.sign.get", json!({ "envelope_id": ids.envelope })),
        ("core.ticket.create", json!({ "title": "T" })),
        ("core.ticket.find", json!({})),
        ("core.ticket.get", json!({ "ticket_id": ids.ticket })),
        ("core.ticket.update", json!({ "ticket_id": ids.ticket })),
        (
            "core.ticket.note",
            json!({ "ticket_id": ids.ticket, "body": "b" }),
        ),
        ("core.ticket.escalate", json!({ "ticket_id": ids.ticket })),
        ("core.timesheet.check", json!({ "check": "missing" })),
        ("core.workforce.expiring_certifications", json!({})),
        ("core.triage.options", json!({})),
        (
            "core.triage.apply",
            json!({ "ticket_id": any, "queue": "q", "priority": "p3" }),
        ),
        (
            "core.ticket.insight",
            json!({ "ticket_id": any, "summary": "s" }),
        ),
        (
            "core.change.decide",
            json!({ "ticket_id": any, "decision": "approved" }),
        ),
        ("core.scope.context", json!({ "scope_id": any })),
        ("core.scope.write", json!({ "scope_id": any })),
        ("core.scope.estimate_context", json!({ "scope_id": any })),
        ("core.scope.write_estimate", json!({ "scope_id": any })),
        ("core.sales.log_email", json!({ "email_id": any })),
        (
            "core.quote.review",
            json!({ "review_id": any, "decision": "approved" }),
        ),
        (
            "core.invoice.review",
            json!({ "review_id": any, "decision": "approved" }),
        ),
        (
            "core.invoice.sync_result",
            json!({ "invoice_id": any, "ok": true }),
        ),
        (
            "core.expense.sync_result",
            json!({ "report_id": any, "ok": true }),
        ),
        ("core.invoice.unpaid", json!({ "target": "x" })),
        (
            "core.invoice.status",
            json!({ "target": "x", "statuses": [] }),
        ),
        (
            "core.project.scope.decide",
            json!({ "scope_change_id": any, "decision": "approved" }),
        ),
        ("core.project.status", json!({})),
        (
            "core.project.report",
            json!({ "project_id": any, "body": "b" }),
        ),
        (
            "core.sales_order.from_quote",
            json!({ "quote_id": ids.quote }),
        ),
    ]
}

struct Ids {
    ticket: Uuid,
    story: Uuid,
    request: Uuid,
    quote: Uuid,
    device: Uuid,
    envelope: Uuid,
    scan: Uuid,
    found: Uuid,
}

struct H {
    pools: TestPools,
    engine: Engine,
}

impl H {
    /// Runs one step at `org`: how the run ended and its error.
    async fn step(&self, org: Uuid, step: &str, with: &Json) -> (RunStatus, Option<Json>) {
        let document = json!({
            "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
            "metadata": { "key": "t", "name": "T" },
            "spec": { "steps": [{ "id": "s", "type": step, "with": with }] },
        });
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: None,
                    version: None,
                    document: Some(document),
                    trigger_type: "manual".into(),
                    trigger: json!({}),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap_or_else(|e| panic!("{step}: {e}"));
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.engine.drain("client-org-modules", 50).await.unwrap();
            let (status, error): (RunStatus, Option<Json>) =
                sqlx::query_as("SELECT status, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, error);
            }
            assert!(Instant::now() < deadline, "{step} didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn kind(error: Option<&Json>) -> &str {
    error.and_then(|e| e["kind"].as_str()).unwrap_or("")
}

async fn insert(pools: &TestPools, sql: &str, binds: &[Uuid]) {
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()));
    for b in binds {
        q = q.bind(*b);
    }
    q.execute(&pools.owner)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

#[tokio::test]
async fn module_gated_steps_run_at_client_organizations() {
    let Some(db) = isolated("client_org_modules").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let client = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(client)
    .bind(root)
    .bind(unique("client"))
    .execute(&pools.owner)
    .await
    .unwrap();
    let ids = fixtures(&pools, client).await;
    let h = H {
        engine: Engine::new(
            pools.app.clone(),
            huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
        )
        .with_storage(huxley_storage::Storage::memory()),
        pools,
    };
    let steps = gated(&ids);
    let ctx = RequestContext::system(Via::System);

    // Every module off: each step stops on its module check.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    for m in huxley_modules::REGISTRY.iter().rev() {
        huxley_modules::set_enabled(&mut tx, &ctx, m.key, false, true)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let mut wrong = Vec::new();
    for (step, with) in &steps {
        let (status, error) = h.step(client, step, with).await;
        if status != RunStatus::Failed || kind(error.as_ref()) != "module_disabled" {
            wrong.push(format!("{step}: {status:?} {error:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "with modules off, these didn't stop on module_disabled:\n{}",
        wrong.join("\n")
    );

    // Every module on: none of them says its module is off.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    for m in huxley_modules::REGISTRY {
        huxley_modules::set_enabled(&mut tx, &ctx, m.key, true, true)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let mut wrong = Vec::new();
    for (step, with) in &steps {
        let (status, error) = h.step(client, step, with).await;
        if kind(error.as_ref()) == "module_disabled" {
            wrong.push(format!("{step}: {status:?} {error:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "at a client organization with modules on, these said the module was off:\n{}",
        wrong.join("\n")
    );
}

/// Records at `client` for the steps that look one up before checking
/// their module.
async fn fixtures(pools: &TestPools, client: Uuid) -> Ids {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let ticket = huxley_servicedesk::tickets::create(
        &mut tx,
        &ctx,
        &huxley_servicedesk::tickets::NewTicket {
            org_id: client,
            title: "Printer jammed".into(),
            ..Default::default()
        },
        "T",
        None,
    )
    .await
    .unwrap()
    .id;
    let story = huxley_dev::stories::create(
        &mut tx,
        &ctx,
        client,
        &serde_json::from_value(json!({ "title": "Single sign-on" })).unwrap(),
    )
    .await
    .unwrap()
    .id;
    let quote = huxley_sales::quotes::create(
        &mut tx,
        &ctx,
        client,
        &serde_json::from_value(json!({ "title": "Laptops" })).unwrap(),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let ids = Ids {
        ticket,
        story,
        quote,
        request: Uuid::now_v7(),
        device: Uuid::now_v7(),
        envelope: Uuid::now_v7(),
        scan: Uuid::now_v7(),
        found: Uuid::now_v7(),
    };
    insert(
        pools,
        "INSERT INTO storefront_requests (id, org_id, requester_name, currency) VALUES ($1, $2, 'Ada', 'USD')",
        &[ids.request, client],
    )
    .await;
    insert(
        pools,
        "INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint, identity_key_hash) \
         VALUES ($1, $2, 'active', 'web-01', 'linux', '\\x00', 'kem', '\\x00')",
        &[ids.device, client],
    )
    .await;
    insert(
        pools,
        "INSERT INTO discovery_scans (id, org_id, source, status) VALUES ($1, $2, 'import', 'succeeded')",
        &[ids.scan, client],
    )
    .await;
    insert(
        pools,
        "INSERT INTO discovered_devices (id, org_id, display_name) VALUES ($1, $2, 'Found')",
        &[ids.found, client],
    )
    .await;
    insert(
        pools,
        "INSERT INTO sign_envelopes (id, org_id, title) VALUES ($1, $2, 'Agreement')",
        &[ids.envelope, client],
    )
    .await;
    ids
}
