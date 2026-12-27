//! Approvals on the approval step (sc-333 slice 4, ADR-011): purchase
//! orders, dashboards, timesheets and time off decided by a workflow's
//! `approval` step and the module's `decide` step. The decide step takes
//! the decision and its approver from the approval itself, and re-checks
//! the module's rules: a workflow that asks someone else can't widen who
//! may approve.

use std::time::{Duration, Instant};

use huxley_core::{Actor, RequestContext, Via};
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::approval::Verdict;
use huxley_engine::{Engine, RunStatus, StartRun};
use huxley_inventory::orders::{self, Status, Step, StepInput};
use serde_json::{Value as Json, json};
use uuid::Uuid;

mod support;

const APPROVE_PO: &str = include_str!(
    "../../huxley-packs/builtin/purchase-approvals/workflows/approve-purchase-order.yaml"
);
const REORDER: &str = include_str!(
    "../../huxley-packs/builtin/inventory-stock-alerts/workflows/reorder-low-stock.yaml"
);
const PO_DECIDED: &str = include_str!(
    "../../huxley-packs/builtin/purchase-approvals/workflows/notify-purchase-order-decided.yaml"
);
const APPROVE_DASHBOARD: &str = include_str!(
    "../../huxley-packs/builtin/dashboard-publishing/workflows/approve-dashboard.yaml"
);
const TIMESHEET_SUBMITTED: &str = include_str!(
    "../../huxley-packs/builtin/workforce-approvals/workflows/notify-timesheet-submitted.yaml"
);
const TIMESHEET_DECIDED: &str = include_str!(
    "../../huxley-packs/builtin/workforce-approvals/workflows/notify-timesheet-decided.yaml"
);
const TIME_OFF_REQUESTED: &str = include_str!(
    "../../huxley-packs/builtin/workforce-approvals/workflows/notify-time-off-requested.yaml"
);

fn as_user(user: Uuid) -> RequestContext {
    RequestContext::system(Via::System).with_actor(Actor::User(user))
}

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

/// Gives `user` a role holding `permissions` at `org`.
async fn grant(pools: &TestPools, user: Uuid, org: Uuid, permissions: &[&str]) {
    let role = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO roles (id, key, name, description, is_system, permissions) \
         VALUES ($1, $2, $2, '', false, $3)",
    )
    .bind(role)
    .bind(format!("r{}", role.simple()))
    .bind(permissions)
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(user)
    .bind(role)
    .bind(org)
    .execute(&pools.owner)
    .await
    .unwrap();
}

fn document(yaml: &str) -> Json {
    serde_json::to_value(huxley_hwf::parse_yaml(yaml).unwrap()).unwrap()
}

/// An inline workflow of `steps`.
fn inline(steps: &str) -> Json {
    document(&format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{steps}"
    ))
}

/// The latest `event` about `subject`: its payload.
async fn payload(pools: &TestPools, event: &str, subject: Uuid) -> Json {
    sqlx::query_scalar(
        "SELECT payload FROM events_outbox WHERE event_type = $1 AND subject_id = $2 \
          ORDER BY occurred_at DESC, id DESC LIMIT 1",
    )
    .bind(event)
    .bind(subject)
    .fetch_one(&pools.owner)
    .await
    .unwrap_or_else(|e| panic!("no {event} about {subject}: {e}"))
}

struct H {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
}

impl H {
    async fn start(&self, org: Uuid, document: Json, inputs: Json) -> Uuid {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let run = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: None,
                    version: None,
                    document: Some(document),
                    trigger_type: "event".into(),
                    trigger: json!({}),
                    inputs,
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        run
    }

    /// The approval `run` waits on, and its staff approvers.
    async fn waiting(&self, run: Uuid) -> (Uuid, Vec<Uuid>) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.engine.drain("decisions", 20).await.unwrap();
            let pending: Option<(Uuid, Vec<Uuid>)> = sqlx::query_as(
                "SELECT id, approvers FROM approvals WHERE run_id = $1 AND status = 'pending'",
            )
            .bind(run)
            .fetch_optional(&self.pools.owner)
            .await
            .unwrap();
            if let Some(found) = pending {
                return found;
            }
            assert!(Instant::now() < deadline, "no approval asked for");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Runs `run` to its end: its status and error.
    async fn finish(&self, run: Uuid) -> (RunStatus, Option<Json>) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.engine.drain("decisions", 20).await.unwrap();
            let (status, error): (RunStatus, Option<Json>) =
                sqlx::query_as("SELECT status, error FROM runs WHERE id = $1")
                    .bind(run)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, error);
            }
            assert!(Instant::now() < deadline, "the run didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Runs `document` until it asks for approval, has `user` decide it,
    /// and runs it to its end.
    async fn decided_by(
        &self,
        org: Uuid,
        document: Json,
        inputs: Json,
        user: Uuid,
        verdict: Verdict,
    ) -> (RunStatus, Option<Json>) {
        let run = self.start(org, document, inputs).await;
        let (approval, _) = self.waiting(run).await;
        self.engine
            .decide_approval_as(
                &RequestContext::system(Via::System),
                approval,
                user,
                verdict,
                None,
            )
            .await
            .unwrap();
        self.finish(run).await
    }

    /// A step's error kind, from a failed run's error.
    fn kind(error: Option<&Json>) -> String {
        let e = error.cloned().unwrap_or_default();
        e["kind"]
            .as_str()
            .or_else(|| e["error"]["kind"].as_str())
            .unwrap_or_else(|| panic!("no error kind: {e}"))
            .to_owned()
    }
}

/// An MSP with inventory on, and a vendor: `(h, msp, vendor)`.
async fn world(prefix: &str) -> Option<(H, Uuid, Uuid)> {
    let db = isolated(prefix).await?;
    let pools = db.pools.clone();
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let engine = Engine::new(pools.app.clone(), crypto);
    let root = ensure_root(&pools).await;
    let system = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["inventory", "workforce"] {
        huxley_modules::set_enabled(&mut tx, &system, module, true, true)
            .await
            .unwrap();
    }
    let msp = huxley_orgs::create(
        &mut tx,
        &system,
        root,
        huxley_orgs::OrgKind::Provider,
        "MSP",
    )
    .await
    .unwrap()
    .id;
    let vendor = huxley_inventory::vendors::create(
        &mut tx,
        &system,
        msp,
        &serde_json::from_value(json!({ "name": "Ingram", "currency": "USD" })).unwrap(),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    Some((
        H {
            _db: db,
            pools,
            engine,
        },
        msp,
        vendor,
    ))
}

/// A submitted order for 500 at `msp`, over its threshold of 100, where
/// submitters may not approve their own.
async fn submitted(h: &H, msp: Uuid, vendor: Uuid, by: Uuid) -> orders::Order {
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let ctx = as_user(by);
    orders::set_approval_above(&mut tx, &ctx, msp, Some(100.into()))
        .await
        .unwrap();
    orders::set_submitter_may_approve(&mut tx, &ctx, msp, false)
        .await
        .unwrap();
    let o = orders::create(
        &mut tx,
        &ctx,
        msp,
        &serde_json::from_value(json!({ "vendorId": vendor, "lines": [
            { "name": "Switch", "quantity": 1, "unitCost": "500" }
        ] }))
        .unwrap(),
    )
    .await
    .unwrap();
    let o = orders::step(
        &mut tx,
        &ctx,
        o.id,
        &StepInput {
            step: Step::Submit,
            version: o.version,
            comment: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(o.status, Status::Submitted);
    o
}

async fn order(h: &H, id: Uuid) -> orders::Order {
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let o = orders::get(&mut tx, id).await.unwrap();
    tx.commit().await.unwrap();
    o
}

const BUYER: &[&str] = &[
    "procurement:read",
    "procurement:write",
    "procurement:approve",
];

#[tokio::test]
async fn a_submitted_purchase_order_is_approved_through_the_approval_step() {
    let Some((h, msp, vendor)) = world("po_approval").await else {
        return;
    };
    let (buyer, approver) = (
        person(&h.pools, "Bea Buyer").await,
        person(&h.pools, "Al Approver").await,
    );
    grant(&h.pools, buyer, msp, BUYER).await;
    grant(&h.pools, approver, msp, BUYER).await;
    let o = submitted(&h, msp, vendor, buyer).await;

    // The event says who may approve: not the buyer, who submitted it.
    let inputs = payload(&h.pools, "purchase_order.submitted", o.id).await;
    assert_eq!(inputs["approvers"], json!([format!("user:{approver}")]));
    assert_eq!(inputs["submittedBy"], json!(buyer));

    let run = h.start(msp, document(APPROVE_PO), inputs).await;
    let (approval, approvers) = h.waiting(run).await;
    assert_eq!(approvers, [approver]);
    h.engine
        .decide_approval_as(
            &RequestContext::system(Via::System),
            approval,
            approver,
            Verdict::Approve,
            None,
        )
        .await
        .unwrap();
    let (status, error) = h.finish(run).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let after = order(&h, o.id).await;
    assert_eq!(after.status, Status::Approved);
    assert_eq!(after.approved_by_name.as_deref(), Some("Al Approver"));

    // The buyer hears it was approved.
    assert!(support::on_latest_event(&h.engine, &h.pools.owner, msp, PO_DECIDED, o.id).await);
    let told = support::told(&h.pools.owner, buyer).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(
        told[0].1,
        format!("PO-{} to Ingram was approved", after.number)
    );
}

#[tokio::test]
async fn a_workflow_cant_widen_who_approves_a_purchase_order() {
    let Some((h, msp, vendor)) = world("po_widen").await else {
        return;
    };
    let (buyer, clerk) = (
        person(&h.pools, "Bea Buyer").await,
        person(&h.pools, "Cy Clerk").await,
    );
    grant(&h.pools, buyer, msp, BUYER).await;
    grant(&h.pools, clerk, msp, &["procurement:read"]).await;
    let o = submitted(&h, msp, vendor, buyer).await;
    let ask = |who: Uuid| {
        inline(&format!(
            "    - id: review\n      type: approval\n      title: Approve it\n      approvers: user:{who}\n      expires: 1d\n\
             \x20   - id: decide\n      type: core.purchase_order.decide\n      with:\n        purchase_order_id: \"{}\"\n        approval: review\n",
            o.id
        ))
    };

    // Someone without procurement:approve, asked by the workflow.
    let (status, error) = h
        .decided_by(msp, ask(clerk), json!({}), clerk, Verdict::Approve)
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(H::kind(error.as_ref()), "forbidden", "{error:?}");
    assert_eq!(order(&h, o.id).await.status, Status::Submitted);

    // The buyer, who may not approve their own order.
    let (status, error) = h
        .decided_by(msp, ask(buyer), json!({}), buyer, Verdict::Approve)
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(H::kind(error.as_ref()), "conflict", "{error:?}");
    assert_eq!(order(&h, o.id).await.status, Status::Submitted);

    // A step can't claim a decision from an approval that isn't in its run.
    let run = h
        .start(
            msp,
            inline(&format!(
                "    - id: decide\n      type: core.purchase_order.decide\n      with:\n        purchase_order_id: \"{}\"\n        approval: review\n",
                o.id
            )),
            json!({}),
        )
        .await;
    let (status, error) = h.finish(run).await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(H::kind(error.as_ref()), "input", "{error:?}");

    // The workflow's own decision: sent back, with its comment.
    let run = h
        .start(
            msp,
            inline(&format!(
                "    - id: decide\n      type: core.purchase_order.decide\n      with:\n        purchase_order_id: \"{}\"\n        decision: rejected\n        comment: Over budget\n",
                o.id
            )),
            json!({}),
        )
        .await;
    let (status, error) = h.finish(run).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let back = order(&h, o.id).await;
    assert_eq!(back.status, Status::Draft);
    assert_eq!(back.rejection.as_deref(), Some("Over budget"));

    // Reordering with nothing low drafts nothing.
    let run = h
        .start(
            msp,
            inline("    - id: reorder\n      type: core.purchase_order.reorder\n"),
            json!({}),
        )
        .await;
    let (status, error) = h.finish(run).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let out: Json = sqlx::query_scalar(
        "SELECT output FROM step_runs WHERE run_id = $1 AND step_key = 'reorder'",
    )
    .bind(run)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(out, json!({ "orders": [], "noVendor": [] }));
}

/// sc-364: Low stock alerts' reorder workflow ships switched off, on
/// `stock.low`; run, it drafts orders for what's low (nothing here).
#[tokio::test]
async fn the_shipped_reorder_workflow_is_off_and_reorders() {
    let Some((h, msp, _)) = world("po_reorder").await else {
        return;
    };
    let workflow = document(REORDER);
    assert_eq!(workflow["spec"]["triggers"][0]["event"], "stock.low");
    assert_eq!(workflow["spec"]["triggers"][0]["disabled"], true);
    let run = h.start(msp, workflow, json!({})).await;
    let (status, error) = h.finish(run).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let outputs: Json = sqlx::query_scalar("SELECT outputs FROM runs WHERE id = $1")
        .bind(run)
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(outputs, json!({ "orders": 0, "noVendor": [] }), "{outputs}");
}

/// `author`'s personal dashboard at `org`, submitted for publishing.
async fn dashboard_submitted(h: &H, org: Uuid, author: Uuid, name: &str) -> Uuid {
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let ctx = as_user(author);
    let widget = json!({ "id": "open", "x": 0, "y": 0, "w": 3, "h": 2, "title": "Tickets",
                         "inline": { "query": { "source": "tickets", "measures": [{ "fn": "count" }] },
                                     "visual": { "type": "number" } } });
    let d = huxley_analytics::dashboards::create(
        &mut tx,
        &ctx,
        org,
        Some(author),
        None,
        &serde_json::from_value(json!({ "name": name, "spec": { "cells": [widget] } })).unwrap(),
    )
    .await
    .unwrap();
    let s = huxley_analytics::publishing::submit(
        &mut tx,
        &ctx,
        author,
        d.id.parse().unwrap(),
        &serde_json::from_value(json!({})).unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    tx.commit().await.unwrap();
    s.id
}

async fn submission_status(h: &H, id: Uuid) -> (String, Option<Uuid>, Option<String>) {
    sqlx::query_as(
        "SELECT status::text, decided_by, comment FROM dashboard_submissions WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
async fn dashboards_are_published_through_the_approval_step() {
    let Some((h, msp, _)) = world("dashboard_approval").await else {
        return;
    };
    let (author, approver) = (
        person(&h.pools, "Ann Author").await,
        person(&h.pools, "Pat Publisher").await,
    );
    grant(
        &h.pools,
        author,
        msp,
        &["dashboard:read", "dashboard:manage", "ticket:read"],
    )
    .await;
    grant(&h.pools, approver, msp, &["dashboard:manage"]).await;
    let first = dashboard_submitted(&h, msp, author, "Ops board").await;
    let dashboard: Uuid =
        sqlx::query_scalar("SELECT dashboard_id FROM dashboard_submissions WHERE id = $1")
            .bind(first)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    let inputs = payload(&h.pools, "dashboard.submitted", dashboard).await;
    // Its author holds dashboard:manage too, but isn't asked.
    assert_eq!(inputs["approvers"], json!([format!("user:{approver}")]));
    let (status, error) = h
        .decided_by(
            msp,
            document(APPROVE_DASHBOARD),
            inputs,
            approver,
            Verdict::Approve,
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        submission_status(&h, first).await,
        ("approved".into(), Some(approver), None)
    );

    // Asked by a workflow, the author still can't approve their own.
    let second = dashboard_submitted(&h, msp, author, "Sales board").await;
    let ask = inline(&format!(
        "    - id: review\n      type: approval\n      title: Publish it\n      approvers: user:{author}\n      expires: 1d\n\
         \x20   - id: decide\n      type: core.dashboard.decide\n      with:\n        submission_id: \"{second}\"\n        approval: review\n"
    ));
    let (status, error) = h
        .decided_by(msp, ask, json!({}), author, Verdict::Approve)
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(H::kind(error.as_ref()), "forbidden", "{error:?}");
    assert_eq!(submission_status(&h, second).await.0, "pending");
    // Sent back by the approver through an approval: their name stands in
    // for the comment they didn't give.
    let ask = inline(&format!(
        "    - id: review\n      type: approval\n      title: Publish it\n      approvers: user:{approver}\n      expires: 1d\n\
         \x20   - id: decide\n      type: core.dashboard.decide\n      with:\n        submission_id: \"{second}\"\n        approval: review\n"
    ));
    let (status, error) = h
        .decided_by(msp, ask, json!({}), approver, Verdict::Reject)
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        submission_status(&h, second).await,
        (
            "rejected".into(),
            Some(approver),
            Some("Sent back by Pat Publisher.".into())
        )
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a timesheet, then time off, start to finish
async fn timesheets_and_time_off_can_be_decided_in_a_workflow() {
    let Some((h, _, _)) = world("workforce_approval").await else {
        return;
    };
    let root = ensure_root(&h.pools).await;
    let (tech, lead, manager, outsider) = (
        person(&h.pools, "Tess Tech").await,
        person(&h.pools, "Lee Lead").await,
        person(&h.pools, "Max Manager").await,
        person(&h.pools, "Otto Outsider").await,
    );
    let team = Uuid::now_v7();
    sqlx::query("INSERT INTO teams (id, name) VALUES ($1, 'Field')")
        .bind(team)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO team_members (team_id, user_id, lead) VALUES ($1, $2, false), ($1, $3, true)",
    )
    .bind(team)
    .bind(tech)
    .bind(lead)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    grant(&h.pools, lead, root, &["timesheet:approve"]).await;
    grant(&h.pools, manager, root, &["workforce:manage"]).await;

    // A timesheet, submitted: its lead is told, and decides it in a workflow.
    let today = time::OffsetDateTime::now_utc().date();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let period = huxley_workforce::timesheets::for_day(&mut tx, tech, today)
        .await
        .unwrap()
        .period_start;
    let start = huxley_workforce::timesheets::parse_day("p", &period).unwrap();
    let sheet =
        huxley_workforce::timesheets::submit(&mut tx, &as_user(tech), tech, start, None, today)
            .await
            .unwrap()
            .id
            .unwrap();
    tx.commit().await.unwrap();
    let inputs = payload(&h.pools, "timesheet.submitted", tech).await;
    assert_eq!(inputs["lead_recipients"], json!([format!("user:{lead}")]));
    assert!(
        support::on_latest_event(&h.engine, &h.pools.owner, root, TIMESHEET_SUBMITTED, tech).await
    );
    assert_eq!(support::told(&h.pools.owner, lead).await.len(), 1);
    let ask = |who: &str, id: Uuid, step: &str, field: &str| {
        inline(&format!(
            "    - id: review\n      type: approval\n      title: Decide it\n      approvers: \"{who}\"\n      expires: 1d\n\
             \x20   - id: decide\n      type: {step}\n      with:\n        {field}: \"{id}\"\n        approval: review\n"
        ))
    };
    // Someone who doesn't review the tech's timesheets, asked by the workflow.
    let (status, error) = h
        .decided_by(
            root,
            ask(
                &format!("user:{outsider}"),
                sheet,
                "core.timesheet.decide",
                "timesheet_id",
            ),
            json!({}),
            outsider,
            Verdict::Approve,
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(H::kind(error.as_ref()), "forbidden", "{error:?}");
    let (status, error) = h
        .decided_by(
            root,
            ask(
                "{{ inputs.lead_recipients }}",
                sheet,
                "core.timesheet.decide",
                "timesheet_id",
            ),
            inputs,
            lead,
            Verdict::Approve,
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let approved = payload(&h.pools, "timesheet.approved", tech).await;
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["by"], json!(lead));
    assert!(
        support::on_latest_event(&h.engine, &h.pools.owner, root, TIMESHEET_DECIDED, tech).await
    );
    assert!(
        support::told(&h.pools.owner, tech).await[0]
            .1
            .ends_with("was approved")
    );

    // Time off: managers are told; only one of them may decide it.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let away = huxley_workforce::availability::request(
        &mut tx,
        &as_user(tech),
        tech,
        &serde_json::from_value(json!({
            "startsOn": (today + time::Duration::days(30)).to_string(),
            "endsOn": (today + time::Duration::days(32)).to_string(),
            "kind": "vacation"
        }))
        .unwrap(),
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(
        support::on_latest_event(&h.engine, &h.pools.owner, root, TIME_OFF_REQUESTED, tech).await
    );
    assert_eq!(support::told(&h.pools.owner, manager).await.len(), 1);
    let (status, error) = h
        .decided_by(
            root,
            ask(
                &format!("user:{lead}"),
                away.id,
                "core.time_off.decide",
                "time_off_id",
            ),
            json!({}),
            lead,
            Verdict::Approve,
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(H::kind(error.as_ref()), "forbidden", "{error:?}");
    // Declined by the workflow itself.
    let run = h
        .start(
            root,
            inline(&format!(
                "    - id: decide\n      type: core.time_off.decide\n      with:\n        time_off_id: \"{}\"\n        decision: declined\n",
                away.id
            )),
            json!({}),
        )
        .await;
    let (status, error) = h.finish(run).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let declined = payload(&h.pools, "time_off.declined", tech).await;
    assert_eq!(declined["status"], "declined");
}
