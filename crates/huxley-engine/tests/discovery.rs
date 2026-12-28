//! Network discovery steps at a client organization against a real
//! PostgreSQL (ADR-158): `core.discovery.ingest` keeps recorded devices as
//! a scan and matches them, `core.discovery.reconcile` matches the scan
//! again without new devices, `core.discovery.list_devices` lists them,
//! `core.discovery.approve` and `ignore` decide on them as a run identity
//! holding `discovery:review`, and organizations outside the run's are out
//! of reach.

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

struct H {
    pools: TestPools,
    engine: Engine,
}

impl H {
    /// Runs one step at `org`: how the run ended, the step's output and the error.
    async fn step(&self, org: Uuid, step: &str, with: &Json) -> (RunStatus, Json, Option<Json>) {
        self.step_as(org, None, step, with).await
    }

    /// Runs one step at `org` as `actor`.
    async fn step_as(
        &self,
        org: Uuid,
        actor: Option<Uuid>,
        step: &str,
        with: &Json,
    ) -> (RunStatus, Json, Option<Json>) {
        let document = json!({
            "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
            "metadata": { "key": "t", "name": "T" },
            "spec": { "steps": [{ "id": "s", "type": step, "with": with }],
                      "outputs": { "out": "{{ steps.s.output }}" } },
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
                    actor_id: actor,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.engine.drain("discovery", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, outputs.unwrap_or_default()["out"].clone(), error);
            }
            assert!(Instant::now() < deadline, "{step} didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// A person holding `permissions` at `org`.
async fn person(pools: &TestPools, org: Uuid, permissions: &[&str]) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, 'Reviewer')")
        .bind(id)
        .bind(format!("{}@example.com", id.simple()))
        .execute(&pools.owner)
        .await
        .unwrap();
    let role = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO roles (id, key, name, description, is_system, permissions) VALUES ($1, $2, $2, '', false, $3)",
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
    .bind(id)
    .bind(role)
    .bind(org)
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

async fn client(pools: &TestPools, root: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(id)
    .bind(root)
    .bind(unique("client"))
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, step by step
async fn ingested_devices_are_found_listed_and_kept_to_their_organization() {
    let Some(db) = isolated("discovery_steps").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "cmdb", true, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let acme = client(&pools, root).await;
    let other = client(&pools, root).await;
    let h = H {
        engine: Engine::new(
            pools.app.clone(),
            huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
        ),
        pools,
    };

    let fixtures: Vec<Json> = serde_json::from_str(include_str!(
        "../../huxley-discovery/tests/fixtures/devices.json"
    ))
    .unwrap();
    let hosts: Vec<Json> = fixtures
        .iter()
        .flat_map(|c| c["hosts"].as_array().unwrap().clone())
        .collect();

    let (status, out, error) = h
        .step(
            acme,
            "core.discovery.ingest",
            &json!({ "hosts": hosts, "source": "dhcp" }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert!(out["found"].as_u64().unwrap() >= 12, "{out}");
    assert_eq!(out["new"], out["found"]);
    assert_eq!(out["review"], out["found"]);
    let scan = out["scanId"].as_str().unwrap().to_owned();
    let source: String =
        sqlx::query_scalar("SELECT source FROM discovery_scans WHERE id = $1::uuid")
            .bind(&scan)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(source, "dhcp");

    // Matching the scan again finds the same devices.
    let (status, again, error) = h
        .step(
            acme,
            "core.discovery.reconcile",
            &json!({ "scan_id": scan }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(again["found"], out["found"]);
    assert_eq!(again["new"], 0);

    let (status, listed, error) = h
        .step(
            acme,
            "core.discovery.list_devices",
            &json!({ "status": "new", "suggested_type": "switch" }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let names: Vec<&str> = listed["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["displayName"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"SW-CORE-01"), "{names:?}");
    let ids: Vec<&str> = listed["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    let listed_switch = ids[0].to_owned();
    let listed_rest: Vec<String> = ids[1..].iter().map(|s| (*s).to_owned()).collect();
    assert!(
        listed["devices"][0]["evidence"]
            .as_array()
            .is_some_and(|e| !e.is_empty())
    );

    // Another client sees none of it, and can't reach the scan.
    let (_, listed, _) = h
        .step(other, "core.discovery.list_devices", &json!({}))
        .await;
    assert_eq!(listed["devices"], json!([]));
    let (status, _, error) = h
        .step(
            other,
            "core.discovery.reconcile",
            &json!({ "scan_id": scan }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "not_found");
    let (status, _, error) = h
        .step(
            other,
            "core.discovery.ingest",
            &json!({ "hosts": [], "org_id": acme }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "not_found");

    // Hostile input is refused before anything is kept.
    let (status, _, error) = h
        .step(
            acme,
            "core.discovery.ingest",
            &json!({ "hosts": [{ "ip": "999.1.1.1" }] }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");

    // Deciding: only as an identity holding discovery:review there.
    let switch = listed_switch;
    let (status, _, error) = h
        .step(
            acme,
            "core.discovery.approve",
            &json!({ "device_ids": [switch] }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "forbidden");
    let reader = person(&h.pools, acme, &["discovery:read"]).await;
    let (status, _, error) = h
        .step_as(
            acme,
            Some(reader),
            "core.discovery.approve",
            &json!({ "device_ids": [switch] }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "forbidden");
    let reviewer = person(&h.pools, acme, &["discovery:review"]).await;
    let (status, out, error) = h
        .step_as(
            acme,
            Some(reviewer),
            "core.discovery.approve",
            &json!({ "device_ids": [switch, Uuid::now_v7()] }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["devices"][0]["status"], "approved", "{out}");
    assert_eq!(out["devices"][0]["suggestedType"], "switch");
    assert_eq!(out["problems"].as_array().unwrap().len(), 1, "{out}");
    let (status, out, error) = h
        .step_as(
            acme,
            Some(reviewer),
            "core.discovery.ignore",
            &json!({ "device_ids": listed_rest, "reason": "Lab kit" }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert!(
        out["devices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["status"] == "ignored"),
        "{out}"
    );
    // Another client's run can't reach them, even as someone who may review
    // there.
    let theirs = person(&h.pools, other, &["discovery:review"]).await;
    let (status, out, _) = h
        .step_as(
            other,
            Some(theirs),
            "core.discovery.ignore",
            &json!({ "device_ids": [switch] }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded);
    assert_eq!(out["devices"], json!([]));
    assert_eq!(out["problems"][0]["reason"], "there's no such device here");
}
