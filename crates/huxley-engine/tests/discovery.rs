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

    // A host that isn't in the format is left out with a warning, and the
    // rest come in (sc-408); a list that isn't one is refused.
    let (status, out, error) = h
        .step(
            acme,
            "core.discovery.ingest",
            &json!({ "hosts": [
                { "ip": "999.1.1.1" },
                5,
                { "ip": "10.9.9.9", "macs": [{ "mac": "00:1b:2c:9e:9e:9e", "via": "api" }] },
            ] }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["found"], 1, "{out}");
    assert_eq!(out["skipped"], 2, "{out}");
    let warnings = out["warnings"].as_array().unwrap();
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .starts_with("hosts/0 (999.1.1.1) left out: ip isn't an IP address"),
        "{out}"
    );
    assert!(
        warnings[1]
            .as_str()
            .unwrap()
            .starts_with("hosts/1 left out"),
        "{out}"
    );
    let (status, _, error) = h
        .step(
            acme,
            "core.discovery.ingest",
            &json!({ "hosts": "all of them" }),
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

/// A profile at `org` with no collectors yet.
async fn profile(pools: &TestPools, org: Uuid, name: &str, enabled: bool) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO discovery_profiles (id, org_id, name, ranges, enabled) \
         VALUES ($1, $2, $3, '{192.168.10.0/24}', $4)",
    )
    .bind(id)
    .bind(org)
    .bind(name)
    .bind(enabled)
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the profile steps, each in turn
async fn profiles_are_listed_scanned_only_through_their_gates_and_missing_devices_announced_once() {
    let Some(db) = isolated("discovery_profile_steps").await else {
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
    let office = profile(&h.pools, acme, "Office", true).await;
    profile(&h.pools, acme, "Lab", false).await;
    let elsewhere = profile(&h.pools, other, "Elsewhere", true).await;

    // At the client: its own profiles only; `enabled` and `allowed` narrow
    // them (allowed: the MSP opted it in and the client didn't object).
    let names = |out: &Json| -> Vec<String> {
        out["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let (status, out, error) = h
        .step(acme, "core.discovery.list_profiles", &json!({}))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(names(&out), ["Lab", "Office"]);
    let (_, out, _) = h
        .step(
            acme,
            "core.discovery.list_profiles",
            &json!({ "enabled": true }),
        )
        .await;
    assert_eq!(names(&out), ["Office"]);
    let (_, out, _) = h
        .step(
            root,
            "core.discovery.list_profiles",
            &json!({ "enabled": true, "allowed": true }),
        )
        .await;
    assert!(names(&out).is_empty(), "nobody opted in yet: {out}");
    for (org, on) in [(acme, true), (other, true)] {
        sqlx::query("INSERT INTO discovery_settings (org_id, enabled) VALUES ($1, $2)")
            .bind(org)
            .bind(on)
            .execute(&h.pools.owner)
            .await
            .unwrap();
    }
    // The client's own off switch wins over the MSP's opt-in.
    sqlx::query("INSERT INTO agent_client_controls (org_id, discovery_allowed) VALUES ($1, false)")
        .bind(other)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let (_, out, _) = h
        .step(
            root,
            "core.discovery.list_profiles",
            &json!({ "enabled": true, "allowed": true }),
        )
        .await;
    assert_eq!(names(&out), ["Office"]);

    // Scanning: another client's profile is out of reach, and one with no
    // collectors (or switched off) says why.
    let (status, _, error) = h
        .step(
            acme,
            "core.discovery.scan",
            &json!({ "profile_id": elsewhere }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "not_found");
    let (status, _, error) = h
        .step(
            acme,
            "core.discovery.scan",
            &json!({ "profile_id": office, "wait": false }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    let error = error.unwrap();
    assert_eq!(error["kind"], "discovery", "{error}");
    assert!(error.to_string().contains("no collectors"), "{error}");

    // Missing devices: once each, only those not seen for `days`.
    let mut ids = Vec::new();
    for (name, status, days) in [
        ("old printer", "approved", 30),
        ("old guest", "ignored", 30),
        ("fresh switch", "approved", 1),
        ("old new one", "new", 20),
    ] {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO discovered_devices (id, org_id, status, display_name, last_seen) \
             VALUES ($1, $2, $3, $4, now() - make_interval(days => $5))",
        )
        .bind(id)
        .bind(acme)
        .bind(status)
        .bind(name)
        .bind(days)
        .execute(&h.pools.owner)
        .await
        .unwrap();
        ids.push(id);
    }
    let (status, _, error) = h
        .step(
            acme,
            "core.discovery.missing_devices",
            &json!({ "days": 0 }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");
    let (status, out, error) = h
        .step(
            acme,
            "core.discovery.missing_devices",
            &json!({ "days": 14 }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["count"], 2, "{out}");
    let (_, again, _) = h
        .step(
            acme,
            "core.discovery.missing_devices",
            &json!({ "days": 14 }),
        )
        .await;
    assert_eq!(again["count"], 0, "announced once");
    let announced: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'discovery.device_missing' AND org_id = $1",
    )
    .bind(acme)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(announced, 2);
    let (status, _, error) = h
        .step(
            other,
            "core.discovery.missing_devices",
            &json!({ "org_id": acme }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "not_found");
}
