//! The engine against a real PostgreSQL. Each test has a database (and job
//! queue) of its own: a test process that exits while holding another
//! test's job would leave it leased past that test's deadline.

use std::time::{Duration, Instant};

use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    org: Uuid,
}

async fn harness() -> Option<Harness> {
    let db = isolated("engine").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let org = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) \
         VALUES ($1, $2, 'provider', $3, '')",
    )
    .bind(org)
    .bind(root)
    .bind(unique("engine"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let engine = Engine::new(
        pools.app.clone(),
        huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
    );
    Some(Harness {
        _db: db,
        pools,
        engine,
        org,
    })
}

fn document(spec: &str) -> Json {
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: test, name: Test }}\nspec:\n{spec}"
    );
    serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap()
}

#[derive(Debug, sqlx::FromRow)]
struct RunRow {
    status: RunStatus,
    outputs: Option<Json>,
    error: Option<Json>,
}

impl Harness {
    async fn start(&self, spec: &str, inputs: Json) -> Uuid {
        self.start_in(self.org, spec, inputs).await
    }

    async fn start_in(&self, org: Uuid, spec: &str, inputs: Json) -> Uuid {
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
                    document: Some(document(spec)),
                    trigger_type: "manual".into(),
                    trigger: json!({}),
                    inputs,
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }

    async fn run(&self, id: Uuid) -> RunRow {
        sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pools.owner)
            .await
            .unwrap()
    }

    /// Processes jobs until the run finishes.
    async fn finish(&self, id: Uuid) -> RunRow {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.engine.drain("test-worker", 50).await.unwrap();
            let run = self.run(id).await;
            if run.status.is_finished() {
                return run;
            }
            assert!(Instant::now() < deadline, "run {id} didn't finish: {run:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Latest attempt of each step: key → (status, output, error).
    async fn steps(&self, id: Uuid) -> Vec<(String, String, Option<Json>, Option<Json>)> {
        sqlx::query_as(
            "SELECT DISTINCT ON (step_key) step_key, status::text, output, error \
               FROM step_runs WHERE run_id = $1 ORDER BY step_key, attempt DESC",
        )
        .bind(id)
        .fetch_all(&self.pools.owner)
        .await
        .unwrap()
    }

    async fn status_of(&self, id: Uuid, key: &str) -> String {
        self.steps(id)
            .await
            .into_iter()
            .find(|s| s.0 == key)
            .map_or_else(|| "missing".into(), |s| s.1)
    }

    async fn jobs(&self, id: Uuid) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE run_id = $1")
            .bind(id)
            .fetch_one(&self.pools.owner)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn pure_steps_run_in_one_pass() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r#"  steps:
    - { id: greet, type: transform, output: "Hello {{ inputs.name }}" }
    - { id: remember, type: set_var, vars: { count: "{{ inputs.n * 2 }}" } }
    - { id: skipped, type: transform, if: "{{ false }}", output: never }
    - id: choose
      type: if
      condition: "{{ run.vars.count > 5 }}"
      then: [ { id: big, type: transform, output: "{{ run.vars.count }} is big" } ]
      else: [ { id: small, type: transform, output: small } ]
    - id: route
      type: switch
      value: "{{ inputs.name | lower }}"
      cases:
        - { when: bob, steps: [ { id: is_bob, type: transform, output: 1 } ] }
        - { when: ada, steps: [ { id: is_ada, type: transform, output: 2 } ] }
  outputs:
    greeting: "{{ steps.greet.output }}"
    branch: "{{ steps.choose.output }}"
    route: "{{ steps.route.output }}"
    skipped: "{{ steps.skipped.output }}"
"#,
            json!({ "name": "Ada", "n": 4 }),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap(),
        json!({ "greeting": "Hello Ada", "branch": "8 is big", "route": 2, "skipped": null })
    );
    assert_eq!(h.status_of(id, "skipped").await, "skipped");
    assert_eq!(h.status_of(id, "small").await, "missing");
    assert_eq!(h.jobs(id).await, 0);
}

#[tokio::test]
async fn foreach_and_parallel_wait_on_scheduled_steps() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r#"  steps:
    - id: each
      type: foreach
      items: "{{ inputs.items }}"
      as: thing
      concurrency: 2
      steps:
        - { id: pause, type: wait, duration: 10ms }
        - { id: shout, type: transform, output: "{{ thing | upper }}{{ loop.index }}" }
    - id: both
      type: parallel
      branches:
        - { id: left, steps: [ { id: l_wait, type: wait, duration: 10ms }, { id: l, type: transform, output: L } ] }
        - { id: right, steps: [ { id: r, type: transform, output: R } ] }
    - id: first
      type: parallel
      join: any
      branches:
        - { id: slow, steps: [ { id: s_wait, type: wait, duration: 1h }, { id: s, type: transform, output: slow } ] }
        - { id: fast, steps: [ { id: f, type: transform, output: fast } ] }
  outputs:
    each: "{{ steps.each.output }}"
    both: "{{ steps.both.output }}"
    first: "{{ steps.first.output }}"
"#,
            json!({ "items": ["a", "b", "c"] }),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap(),
        json!({
            "each": ["A1", "B2", "C3"],
            "both": { "left": "L", "right": "R" },
            "first": { "fast": "fast" },
        })
    );
    // Iteration keys, and the losing branch's wait was cancelled.
    assert_eq!(h.status_of(id, "shout[2]").await, "succeeded");
    assert_eq!(h.status_of(id, "s_wait").await, "cancelled");
    assert_eq!(h.jobs(id).await, 0);
}

#[tokio::test]
async fn errors_are_caught_handled_and_reported() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r#"  steps:
    - id: guarded
      type: try
      steps:
        - { id: boom, type: fail, message: "bad {{ inputs.what }}", code: E1 }
      catch:
        - { id: caught, type: transform, output: "caught {{ error.message }} ({{ error.code }})" }
      finally:
        - { id: tidy, type: transform, output: tidied }
    - { id: shrug, type: fail, message: ignored, continue_on_error: true }
    - { id: typo, type: transform, output: "{{ inputs.missing.deeper }}" }
    - { id: never, type: transform, output: no }
  on_error:
    - { id: report, type: transform, output: "handled {{ error.kind }}" }
"#,
            json!({ "what": "thing" }),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let error = run.error.unwrap();
    assert_eq!(error["kind"], "expression");
    assert!(run.outputs.is_none());
    let steps = h.steps(id).await;
    let output = |key: &str| steps.iter().find(|s| s.0 == key).and_then(|s| s.2.clone());
    assert_eq!(output("guarded"), Some(json!("caught bad thing (E1)")));
    assert_eq!(output("tidy"), Some(json!("tidied")));
    assert_eq!(output("report"), Some(json!("handled expression")));
    assert_eq!(h.status_of(id, "shrug").await, "failed");
    assert_eq!(h.status_of(id, "never").await, "missing");
}

#[tokio::test]
async fn a_step_held_by_a_dead_worker_is_picked_up_again() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r#"  steps:
    - { id: pause, type: wait, duration: 400ms }
    - { id: after, type: transform, output: done }
  outputs: { result: "{{ steps.after.output }}" }
"#,
            json!({}),
        )
        .await;
    // Advance until the wait is scheduled, then "crash" while holding it.
    let deadline = Instant::now() + Duration::from_secs(10);
    while h.status_of(id, "pause").await != "waiting" {
        h.engine.drain("test-worker", 5).await.unwrap();
        assert!(Instant::now() < deadline);
    }
    // Claimed (by a worker that then dies) before it's due, so no other
    // test's worker can take it first.
    let held = sqlx::query(
        "UPDATE jobs SET locked_by = 'crashed', locked_until = now() + interval '1500 milliseconds' \
          WHERE run_id = $1 AND kind = 'step'",
    )
    .bind(id)
    .execute(&h.pools.owner)
    .await
    .unwrap()
    .rows_affected();
    assert_eq!(held, 1);
    tokio::time::sleep(Duration::from_millis(500)).await;
    h.engine.drain("test-worker", 50).await.unwrap();
    assert_eq!(
        h.run(id).await.status,
        RunStatus::Running,
        "due, but still leased"
    );

    // The lease runs out and another worker finishes the run.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap(), json!({ "result": "done" }));
}

#[tokio::test]
async fn cancelling_stops_the_run() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            "  steps:\n    - { id: nap, type: wait, duration: 1h }\n",
            json!({}),
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while h.status_of(id, "nap").await != "waiting" {
        h.engine.drain("test-worker", 5).await.unwrap();
        assert!(Instant::now() < deadline);
    }
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(h.engine.cancel_run(&mut tx, id).await.unwrap());
    tx.commit().await.unwrap();
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Cancelled);
    assert_eq!(h.status_of(id, "nap").await, "cancelled");
    assert_eq!(h.jobs(id).await, 0);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(
        !h.engine.cancel_run(&mut tx, id).await.unwrap(),
        "already finished"
    );
}

#[tokio::test]
async fn runs_time_out() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            "  settings: { timeout: 1s }\n  steps:\n    - { id: nap, type: wait, duration: 1h }\n",
            json!({}),
        )
        .await;
    h.engine.drain("test-worker", 10).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.error.unwrap()["kind"], "timeout");
    assert_eq!(h.status_of(id, "nap").await, "cancelled");
}

#[tokio::test]
async fn decisions_are_journaled_once() {
    let Some(h) = harness().await else { return };
    // The id is generated once even though the run is walked several times.
    let id = h
        .start(
            r#"  steps:
    - { id: made, type: transform, output: "{{ uuid() }}" }
    - { id: pause, type: wait, duration: 5ms }
    - { id: again, type: transform, output: "{{ steps.made.output }}" }
  outputs: { same: "{{ steps.made.output == steps.again.output }}" }
"#,
            json!({}),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.outputs.unwrap(), json!({ "same": true }));
}

/// Publishes a workflow in the harness org.
async fn publish(h: &Harness, key: &str, spec: &str) {
    publish_in(h, h.org, key, spec).await;
}

/// Publishes a workflow in `org`.
async fn publish_in(h: &Harness, org: Uuid, key: &str, spec: &str) {
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: {key}, name: {key} }}\nspec:\n{spec}"
    );
    let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let created = huxley_workflows::create(&mut tx, &ctx, &expr, org, document)
        .await
        .unwrap();
    huxley_workflows::publish(&mut tx, &ctx, &expr, created.summary.id, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn subworkflows_return_outputs_and_failures() {
    let Some(h) = harness().await else { return };
    publish(
        &h,
        "double",
        r#"  inputs: { type: object, required: [n], properties: { n: { type: integer } } }
  steps:
    - { id: pause, type: wait, duration: 5ms }
    - { id: twice, type: transform, output: "{{ inputs.n * 2 }}" }
  outputs: { result: "{{ steps.twice.output }}" }
"#,
    )
    .await;
    publish(
        &h,
        "explode",
        "  steps:\n    - { id: boom, type: fail, message: child broke }\n",
    )
    .await;
    let id = h
        .start(
            r#"  steps:
    - { id: call, type: subworkflow, workflow: double, with: { n: 21 } }
    - { id: fire, type: subworkflow, workflow: double, with: { n: 1 }, wait: false }
    - { id: bad, type: subworkflow, workflow: explode, continue_on_error: true }
    - { id: missing, type: subworkflow, workflow: nowhere, continue_on_error: true }
    - { id: wrong, type: subworkflow, workflow: double, with: { n: "x" }, continue_on_error: true }
  outputs:
    result: "{{ steps.call.output.result }}"
    fired: "{{ steps.fire.output.run_id is defined }}"
    bad: "{{ steps.bad.output.message }}"
    missing: "{{ steps.missing.output.kind }}"
    wrong: "{{ steps.wrong.output.kind }}"
"#,
            json!({}),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap(),
        json!({
            "result": 42,
            "fired": true,
            "bad": "child broke",
            "missing": "definition",
            "wrong": "inputs",
        })
    );
    let children: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT status::text, parent_step_key FROM runs WHERE parent_run_id = $1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(children.len(), 3, "{children:?}");
    assert!(
        children
            .iter()
            .any(|c| c.1.as_deref() == Some("bad") && c.0 == "failed")
    );
}

#[tokio::test]
async fn cancelling_a_parent_cancels_its_children() {
    let Some(h) = harness().await else { return };
    publish(
        &h,
        "sleepy",
        "  steps:\n    - { id: nap, type: wait, duration: 1h }\n",
    )
    .await;
    let id = h
        .start(
            "  steps:\n    - { id: call, type: subworkflow, workflow: sleepy }\n",
            json!({}),
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(10);
    let child = loop {
        h.engine.drain("test-worker", 10).await.unwrap();
        let child: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM runs WHERE parent_run_id = $1 AND status = 'running'",
        )
        .bind(id)
        .fetch_optional(&h.pools.owner)
        .await
        .unwrap();
        if let Some(child) = child {
            break child;
        }
        assert!(Instant::now() < deadline, "child never started");
    };
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    h.engine.cancel_run(&mut tx, id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(h.finish(id).await.status, RunStatus::Cancelled);
    assert_eq!(h.finish(child).await.status, RunStatus::Cancelled);
}

/// Adds a client org under `parent`.
async fn client_org(h: &Harness, parent: Uuid) -> Uuid {
    let org = Uuid::now_v7();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) \
         VALUES ($1, $2, 'client', $3, '')",
    )
    .bind(org)
    .bind(parent)
    .bind(unique("client"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    org
}

#[tokio::test]
async fn subworkflows_are_found_on_the_nearest_ancestor() {
    let Some(h) = harness().await else { return };
    // provider (h.org) → client → site. "shared" is published on the
    // provider and overridden on the client; "only-top" is only on the
    // provider.
    let client = client_org(&h, h.org).await;
    let site = client_org(&h, client).await;
    publish(
        &h,
        "shared",
        "  steps:\n    - { id: x, type: transform, output: 1 }\n  outputs: { from: provider }\n",
    )
    .await;
    publish_in(
        &h,
        client,
        "shared",
        "  steps:\n    - { id: x, type: transform, output: 1 }\n  outputs: { from: client }\n",
    )
    .await;
    publish(
        &h,
        "only-top",
        "  steps:\n    - { id: x, type: transform, output: 1 }\n  outputs: { from: provider }\n",
    )
    .await;
    let spec = r#"  steps:
    - { id: shared, type: subworkflow, workflow: shared }
    - { id: top, type: subworkflow, workflow: only-top }
  outputs:
    shared: "{{ steps.shared.output.from }}"
    top: "{{ steps.top.output.from }}"
"#;
    let id = h.start_in(site, spec, json!({})).await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap(),
        json!({ "shared": "client", "top": "provider" })
    );
    // Children run in the caller's org, not where the workflow lives.
    let orgs: Vec<Uuid> = sqlx::query_scalar("SELECT org_id FROM runs WHERE parent_run_id = $1")
        .bind(id)
        .fetch_all(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(orgs, vec![site, site]);

    // A workflow published only below the caller isn't visible to it.
    let below = h
        .start(
            "  steps:\n    - { id: call, type: subworkflow, workflow: shared, continue_on_error: true }\n  outputs: { from: \"{{ steps.call.output.from }}\" }\n",
            json!({}),
        )
        .await;
    assert_eq!(
        h.finish(below).await.outputs.unwrap(),
        json!({ "from": "provider" })
    );
}

#[tokio::test]
async fn subworkflows_run_in_an_organization_below_with_the_callers_workflow() {
    let Some(h) = harness().await else { return };
    // provider (h.org) → client, and a client of another provider.
    let client = client_org(&h, h.org).await;
    let elsewhere = client_org(&h, client_org(&h, h.org).await).await;
    publish(
        &h,
        "where",
        "  steps:\n    - { id: x, type: transform, output: 1 }\n  outputs: { from: provider }\n",
    )
    .await;
    // The client's own workflow of the same key doesn't stand in for the
    // caller's.
    publish_in(
        &h,
        client,
        "where",
        "  steps:\n    - { id: x, type: transform, output: 1 }\n  outputs: { from: client }\n",
    )
    .await;
    let spec = format!(
        r#"  steps:
    - {{ id: there, type: subworkflow, workflow: where, org_id: "{client}" }}
  outputs:
    from: "{{{{ steps.there.output.from }}}}"
"#
    );
    let id = h.start(&spec, json!({})).await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap(), json!({ "from": "provider" }));
    let orgs: Vec<Uuid> = sqlx::query_scalar("SELECT org_id FROM runs WHERE parent_run_id = $1")
        .bind(id)
        .fetch_all(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(orgs, vec![client]);

    // Only the caller's organization or one below it.
    let spec = format!(
        "  steps:\n    - {{ id: up, type: subworkflow, workflow: where, org_id: \"{}\" }}\n",
        h.org
    );
    let id = h.start_in(client, &spec, json!({})).await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert_eq!(run.error.unwrap()["kind"], "not_found");
    let spec = format!(
        "  steps:\n    - {{ id: across, type: subworkflow, workflow: where, org_id: \"{elsewhere}\" }}\n"
    );
    let id = h.start_in(client, &spec, json!({})).await;
    assert_eq!(h.finish(id).await.status, RunStatus::Failed);
}

#[tokio::test]
async fn subworkflows_stop_at_the_nesting_limit() {
    let Some(h) = harness().await else { return };
    // A workflow that calls itself forever.
    publish(
        &h,
        "forever",
        "  steps:\n    - { id: again, type: subworkflow, workflow: forever }\n",
    )
    .await;
    let id = h
        .start(
            "  steps:\n    - { id: call, type: subworkflow, workflow: forever }\n",
            json!({}),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    // The whole tree, root included, is at most 8 runs deep.
    let depth: i64 = sqlx::query_scalar(
        "WITH RECURSIVE tree AS ( \
             SELECT id, 1 AS depth FROM runs WHERE id = $1 \
             UNION ALL \
             SELECT r.id, t.depth + 1 FROM runs r JOIN tree t ON r.parent_run_id = t.id) \
         SELECT max(depth)::int8 FROM tree",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(depth, 8);
    // The deepest run failed on the limit; the error reaches the root.
    let error = run.error.unwrap().to_string();
    assert!(error.contains("nest at most 8"), "{error}");
}

#[tokio::test]
async fn failed_runs_resume_from_the_failed_step() {
    let Some(h) = harness().await else { return };
    // Fails until the org variable `resume_flag` exists.
    let id = h
        .start(
            r#"  steps:
    - { id: first, type: transform, output: "{{ uuid() }}" }
    - id: loop
      type: foreach
      items: "{{ [1, 2, 3] }}"
      steps:
        - id: check
          type: transform
          output: "{{ vars.resume_flag * item }}"
  outputs:
    first: "{{ steps.first.output }}"
    loop: "{{ steps.loop.output }}"
  on_error:
    - { id: report, type: transform, output: reported }
  finally:
    - { id: last, type: transform, output: "{{ outcome }}" }
"#,
            json!({}),
        )
        .await;
    let failed = h.finish(id).await;
    assert_eq!(failed.status, RunStatus::Failed, "{failed:?}");
    assert_eq!(h.output_of(id, "last").await, Some(json!("failed")));
    let first_output: Json =
        sqlx::query_scalar("SELECT output FROM step_runs WHERE run_id = $1 AND step_key = 'first'")
            .bind(id)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();

    // Fix the cause, then resume.
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let crypto =
        huxley_crypto::Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let input = huxley_variables::VariableInput {
        kind: huxley_variables::VariableType::Number,
        value: json!(10),
        description: None,
        locked: false,
    };
    huxley_variables::set(&mut tx, &ctx, &crypto, h.org, "resume_flag", &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(h.engine.resume_run(&mut tx, id).await.unwrap());
    tx.commit().await.unwrap();

    let resumed = h.finish(id).await;
    assert_eq!(resumed.status, RunStatus::Succeeded, "{resumed:?}");
    let outputs = resumed.outputs.unwrap();
    // Steps that had succeeded weren't run again.
    assert_eq!(outputs["first"], first_output);
    assert_eq!(outputs["loop"], json!([10, 20, 30]));
    // finally ran again, for the new outcome.
    assert_eq!(h.output_of(id, "last").await, Some(json!("succeeded")));
    // The failed attempt is kept, superseded; the retry is attempt 2.
    let attempts: Vec<(i32, String, bool)> = sqlx::query_as(
        "SELECT attempt, status::text, superseded FROM step_runs \
          WHERE run_id = $1 AND step_key = 'check[0]' ORDER BY attempt",
    )
    .bind(id)
    .fetch_all(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        attempts,
        vec![(1, "failed".into(), true), (2, "succeeded".into(), false)]
    );
    // Only failed runs resume.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(!h.engine.resume_run(&mut tx, id).await.unwrap());
}

#[tokio::test]
async fn concurrency_limits_queue_runs() {
    let Some(h) = harness().await else { return };
    publish(
        &h,
        "one-at-a-time",
        "  settings: { concurrency: 1 }\n  steps:\n    - { id: nap, type: wait, duration: 300ms }\n",
    )
    .await;
    let workflow: Uuid =
        sqlx::query_scalar("SELECT id FROM workflows WHERE org_id = $1 AND key = 'one-at-a-time'")
            .bind(h.org)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let mut runs = Vec::new();
    for _ in 0..3 {
        runs.push(
            h.engine
                .start_run(
                    &mut tx,
                    StartRun {
                        org_id: h.org,
                        workflow_id: Some(workflow),
                        version: Some(1),
                        document: None,
                        trigger_type: "manual".into(),
                        trigger: json!({}),
                        inputs: json!({}),
                        actor_id: None,
                    },
                )
                .await
                .unwrap(),
        );
    }
    tx.commit().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut most = 0;
    loop {
        h.engine.drain("test-worker", 20).await.unwrap();
        let (running, done): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE status = 'running'), \
                    count(*) FILTER (WHERE status = 'succeeded') \
               FROM runs WHERE id = ANY($1)",
        )
        .bind(&runs)
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
        most = most.max(running);
        if done == 3 {
            break;
        }
        assert!(Instant::now() < deadline, "runs didn't all finish");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(most, 1, "never more than one at a time");
}

#[tokio::test]
async fn large_payloads_spill_to_object_storage() {
    let Some(mut h) = harness().await else { return };
    let storage = huxley_storage::Storage::memory();
    let config = huxley_engine::EngineConfig {
        payload: huxley_engine::PayloadConfig { spill_kb: 1 },
        ..huxley_engine::EngineConfig::default()
    };
    h.engine = Engine::with_config(
        h.pools.app.clone(),
        huxley_crypto::Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring()),
        &config,
    )
    .with_storage(storage.clone());
    // About 14 KB: over the 1 KB threshold.
    publish(
        &h,
        "big-child",
        "  steps:\n    - { id: make, type: transform, output: \"{{ range(3000) | join(',') }}\" }\n  outputs: { list: \"{{ steps.make.output }}\" }\n",
    )
    .await;
    let id = h
        .start(
            r#"  steps:
    - { id: big, type: transform, output: "{{ range(3000) | join(',') }}" }
    - id: each
      type: foreach
      items: "{{ [1, 2] }}"
      steps:
        - { id: pause, type: wait, duration: 5ms }
        - { id: again, type: transform, output: "{{ steps.big.output }}" }
    - { id: child, type: subworkflow, workflow: big-child }
  outputs:
    size: "{{ steps.big.output | length }}"
    same: "{{ steps.each.output[1] == steps.big.output }}"
    child: "{{ steps.child.output.list == steps.big.output }}"
"#,
            json!({}),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let expected: String = (0..3000)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(
        run.outputs.unwrap(),
        json!({ "size": expected.len(), "same": true, "child": true })
    );

    // The rows hold markers; the values are in storage.
    let rows: Vec<(String, Option<Json>, Option<String>)> = sqlx::query_as(
        "SELECT step_key, output, output_ref FROM step_runs \
          WHERE run_id = $1 AND step_key IN ('big', 'again[1]', 'child') ORDER BY step_key",
    )
    .bind(id)
    .fetch_all(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(rows.len(), 3, "{rows:?}");
    for (key, output, reference) in rows {
        let output = output.unwrap();
        assert!(
            output[huxley_engine::SPILLED]["bytes"].as_u64().unwrap() > 1024,
            "{key}: {output}"
        );
        let reference = reference.unwrap_or_else(|| panic!("{key} has no output_ref"));
        let stored = h.engine.load_payload(&reference).await.unwrap();
        if key == "child" {
            assert_eq!(stored, json!({ "list": expected }), "{key}");
        } else {
            assert_eq!(stored, json!(expected), "{key}");
        }
    }
    // Small values stay in the row.
    let pause: (Option<String>,) = sqlx::query_as(
        "SELECT output_ref FROM step_runs WHERE run_id = $1 AND step_key = 'pause[0]'",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(pause.0, None);
}

#[tokio::test]
async fn subworkflows_act_as_their_parent() {
    let Some(h) = harness().await else { return };
    publish(&h, "leaf", "  steps:\n    - { id: x, type: transform, output: \"{{ actor.id }}\" }\n  outputs: { actor: \"{{ steps.x.output }}\" }\n").await;
    let actor = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, email, display_name, kind) VALUES ($1, $2, 'Bot', 'service')",
    )
    .bind(actor)
    .bind(format!("sa-{}@service.invalid", actor.simple()))
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let id = h
        .engine
        .start_run(
            &mut tx,
            StartRun {
                org_id: h.org,
                workflow_id: None,
                version: None,
                document: Some(document(
                    "  steps:\n    - { id: call, type: subworkflow, workflow: leaf }\n  outputs: { child: \"{{ steps.call.output.actor }}\" }\n",
                )),
                trigger_type: "schedule".into(),
                trigger: json!({}),
                inputs: json!({}),
                actor_id: Some(actor),
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap(), json!({ "child": actor.to_string() }));
    let child: Option<Uuid> =
        sqlx::query_scalar("SELECT actor_id FROM runs WHERE parent_run_id = $1")
            .bind(id)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(child, Some(actor));
}

impl Harness {
    async fn output_of(&self, id: Uuid, key: &str) -> Option<Json> {
        self.steps(id)
            .await
            .into_iter()
            .find(|s| s.0 == key)
            .and_then(|s| s.2)
    }

    async fn cancel(&self, id: Uuid) -> bool {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let cancelled = self.engine.cancel_run(&mut tx, id).await.unwrap();
        tx.commit().await.unwrap();
        cancelled
    }

    /// Processes jobs until step `key` is waiting.
    async fn until_waiting(&self, id: Uuid, key: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.status_of(id, key).await != "waiting" {
            self.engine.drain("test-worker", 5).await.unwrap();
            assert!(Instant::now() < deadline, "{key} never waited");
        }
    }
}

const HANDLERS: &str = r#"  on_error:
    - { id: report, type: transform, output: "failed: {{ error.message }}" }
  on_success:
    - { id: celebrate, type: transform, output: "got {{ outputs.x }}" }
  finally:
    - { id: last, type: transform, output: "{{ outcome }} {{ outputs.x if outputs }} {{ error.kind if error }}" }
"#;

#[tokio::test]
async fn on_success_and_finally_run_after_success() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            &format!(
                "  steps:\n    - {{ id: main, type: transform, output: 7 }}\n  outputs: {{ x: \"{{{{ steps.main.output }}}}\" }}\n{HANDLERS}"
            ),
            json!({}),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap(), json!({ "x": 7 }));
    assert_eq!(h.output_of(id, "celebrate").await, Some(json!("got 7")));
    assert_eq!(h.output_of(id, "last").await, Some(json!("succeeded 7 ")));
    assert_eq!(h.status_of(id, "report").await, "missing");
}

#[tokio::test]
async fn a_failing_on_success_fails_the_run_without_on_error() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r#"  steps:
    - { id: main, type: transform, output: 1 }
  on_error:
    - { id: report, type: transform, output: reported }
  on_success:
    - { id: boom, type: fail, message: nope }
  finally:
    - { id: last, type: transform, output: "{{ outcome }} {{ error.message if error }}" }
"#,
            json!({}),
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert_eq!(run.error.unwrap()["message"], "nope");
    assert_eq!(h.status_of(id, "report").await, "missing");
    assert_eq!(h.output_of(id, "last").await, Some(json!("failed nope")));
}

#[tokio::test]
async fn finally_fails_a_success_but_never_hides_a_failure() {
    let Some(h) = harness().await else { return };
    let succeeded = h
        .start(
            r"  steps:
    - { id: main, type: transform, output: 1 }
  finally:
    - { id: tidy, type: fail, message: tidy failed }
",
            json!({}),
        )
        .await;
    let run = h.finish(succeeded).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert_eq!(run.error.unwrap()["message"], "tidy failed");

    let failed = h
        .start(
            &format!("  steps:\n    - {{ id: main, type: fail, message: first }}\n{HANDLERS}"),
            json!({}),
        )
        .await;
    let run = h.finish(failed).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert_eq!(run.error.unwrap()["message"], "first");
    assert_eq!(
        h.output_of(failed, "report").await,
        Some(json!("failed: first"))
    );
    assert_eq!(h.status_of(failed, "celebrate").await, "missing");
    assert_eq!(
        h.output_of(failed, "last").await,
        Some(json!("failed  fail"))
    );

    let both = h
        .start(
            r"  steps:
    - { id: main, type: fail, message: first }
  finally:
    - { id: tidy, type: fail, message: tidy failed }
",
            json!({}),
        )
        .await;
    let run = h.finish(both).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert_eq!(run.error.unwrap()["message"], "first");
}

#[tokio::test]
async fn cancelling_runs_on_cancel_then_finally() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r#"  steps:
    - { id: nap, type: wait, duration: 1h }
    - { id: after, type: transform, output: no }
  on_cancel:
    - { id: pause, type: wait, duration: 100ms }
    - { id: undo, type: transform, output: undone }
  finally:
    - { id: last, type: transform, output: "{{ outcome }}" }
"#,
            json!({}),
        )
        .await;
    h.until_waiting(id, "nap").await;
    assert!(h.cancel(id).await);
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Cancelled, "{run:?}");
    assert!(run.error.is_none(), "{run:?}");
    assert_eq!(h.status_of(id, "nap").await, "cancelled");
    assert_eq!(h.status_of(id, "after").await, "missing");
    assert_eq!(h.status_of(id, "pause").await, "succeeded");
    assert_eq!(h.output_of(id, "undo").await, Some(json!("undone")));
    assert_eq!(h.output_of(id, "last").await, Some(json!("cancelled")));
    assert_eq!(h.jobs(id).await, 0);
}

#[tokio::test]
async fn cancelling_again_stops_on_cancel() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r"  steps:
    - { id: nap, type: wait, duration: 1h }
  on_cancel:
    - { id: hold, type: wait, duration: 1h }
  finally:
    - { id: last, type: transform, output: never }
",
            json!({}),
        )
        .await;
    h.until_waiting(id, "nap").await;
    assert!(h.cancel(id).await);
    h.until_waiting(id, "hold").await;
    assert_eq!(h.status_of(id, "nap").await, "cancelled");
    assert_eq!(h.run(id).await.status, RunStatus::Running);
    assert!(h.cancel(id).await, "still running its cancel handler");
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Cancelled, "{run:?}");
    assert_eq!(h.status_of(id, "hold").await, "cancelled");
    assert_eq!(h.status_of(id, "last").await, "missing");
    assert_eq!(h.jobs(id).await, 0);
}

#[tokio::test]
async fn a_failing_cancel_handler_still_ends_cancelled() {
    let Some(h) = harness().await else { return };
    let id = h
        .start(
            r#"  steps:
    - { id: nap, type: wait, duration: 1h }
  on_cancel:
    - { id: undo, type: fail, message: could not undo }
  finally:
    - { id: last, type: transform, output: "{{ outcome }}: {{ error.message }}" }
"#,
            json!({}),
        )
        .await;
    h.until_waiting(id, "nap").await;
    assert!(h.cancel(id).await);
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Cancelled, "{run:?}");
    assert_eq!(run.error.unwrap()["message"], "could not undo");
    assert_eq!(
        h.output_of(id, "last").await,
        Some(json!("cancelled: could not undo"))
    );
}
