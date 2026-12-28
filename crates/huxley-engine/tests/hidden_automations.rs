//! sc-333 slice 5: automations that were fixed rules in code, now built-in
//! packs run as shipped against a real PostgreSQL: a merged pull request
//! finishing its story (Development Git), and an agent device's inventory
//! becoming its asset (Agent inventory).

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// A built-in pack's workflow, as shipped.
fn shipped(pack: &str, workflow: &str) -> Json {
    let bytes = huxley_packs::builtin::bytes(&format!("huxley/{pack}"))
        .unwrap_or_else(|| panic!("no pack {pack}"));
    let pack = huxley_packs::Pack::read(bytes).unwrap();
    let text = pack
        .text(&format!("workflows/{workflow}.yaml"))
        .unwrap_or_else(|| panic!("no workflow {workflow}"));
    serde_json::to_value(huxley_hwf::parse_yaml(text).unwrap()).unwrap()
}

/// A shipped workflow's first trigger's filter, evaluated on `event`.
fn passes(document: &Json, event: &Json) -> bool {
    let filter = document["spec"]["triggers"][0]["filter"].as_str().unwrap();
    huxley_expr::Engine::new()
        .eval_condition(filter, &huxley_expr::Scope::new().with("event", event))
        .unwrap()
}

struct H {
    pools: TestPools,
    engine: Engine,
    root: Uuid,
}

impl H {
    /// Runs `document` at `org` to the end: its status, outputs and error.
    async fn run(
        &self,
        org: Uuid,
        document: Json,
        trigger: Json,
        inputs: Json,
    ) -> (RunStatus, Json, Option<Json>) {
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
                    trigger_type: "event".into(),
                    trigger,
                    inputs,
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.engine.drain("hidden-automations", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, outputs.unwrap_or_default(), error);
            }
            assert!(Instant::now() < deadline, "run didn't finish");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The latest `event` about `subject`: its trigger (as the event
    /// dispatcher gives it) and payload.
    async fn event(&self, event: &str, subject: Uuid) -> (Uuid, Json, Json) {
        let (org, payload): (Option<Uuid>, Json) = sqlx::query_as(
            "SELECT org_id, payload FROM events_outbox WHERE event_type = $1 AND subject_id = $2 \
              ORDER BY occurred_at DESC, id DESC LIMIT 1",
        )
        .bind(event)
        .bind(subject)
        .fetch_one(&self.pools.owner)
        .await
        .unwrap_or_else(|e| panic!("no {event} about {subject}: {e}"));
        let trigger =
            json!({ "type": event, "org_id": org, "subject_id": subject, "payload": payload });
        (org.unwrap_or(self.root), trigger, payload)
    }
}

async fn harness(name: &str) -> Option<(huxley_db::testing::IsolatedDb, H)> {
    let db = isolated(name).await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "cmdb", "development"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, true)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let engine = Engine::new(
        pools.app.clone(),
        huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
    );
    Some((
        db,
        H {
            pools,
            engine,
            root,
        },
    ))
}

#[tokio::test]
async fn a_merged_pull_request_finishes_its_story() {
    let Some((_db, h)) = harness("hidden_dev_git").await else {
        return;
    };
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let story = huxley_dev::stories::create(
        &mut tx,
        &ctx,
        h.root,
        &serde_json::from_value(json!({ "title": "Single sign-on" })).unwrap(),
    )
    .await
    .unwrap();
    let source = huxley_dev::git::create_source(
        &mut tx,
        &ctx,
        Uuid::now_v7(),
        &serde_json::from_value(json!({ "name": unique("GitHub"), "provider": "github" })).unwrap(),
        &unique("tok"),
        b"sealed",
    )
    .await
    .unwrap();
    let item = |state: &str| huxley_dev::git::Item {
        kind: huxley_dev::git::Kind::PullRequest,
        repository: "acme/app".into(),
        reference: "12".into(),
        title: Some("Single sign-on".into()),
        url: None,
        state: Some(state.into()),
        author: Some("ada".into()),
        stories: vec![story.number],
    };
    huxley_dev::git::record(&mut tx, &source, &[item("open")])
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // Opened: announced; the finishing workflow's filter says no, and the
    // (switched off) start workflow's says yes.
    let (org, trigger, payload) = h.event("story.git_link_changed", story.id).await;
    assert_eq!(payload["state"], "open");
    assert_eq!(payload["new"], true);
    let finish = shipped("dev-git", "move-on-merge");
    let start = shipped("dev-git", "start-on-pull-request");
    assert!(!passes(&finish, &trigger));
    assert!(passes(&start, &trigger));
    assert_eq!(start["spec"]["triggers"][0]["disabled"], true);
    let (status, out, error) = h.run(org, start, trigger, payload).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["state"], "In Progress", "{out}");

    // The same state again: nothing new to announce.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    huxley_dev::git::record(&mut tx, &source, &[item("open")])
        .await
        .unwrap();
    huxley_dev::git::record(&mut tx, &source, &[item("merged")])
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let announced: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'story.git_link_changed' AND subject_id = $1",
    )
    .bind(story.id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(announced, 2);

    // Merged: the story moves to the first done state, once.
    let (org, trigger, payload) = h.event("story.git_link_changed", story.id).await;
    assert_eq!(payload["from"], "open");
    assert_eq!(payload["state"], "merged");
    assert!(passes(&finish, &trigger));
    let (status, out, error) = h.run(org, finish.clone(), trigger, payload).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["state"], "Done", "{out}");
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let now = huxley_dev::stories::get(&mut tx, story.id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(now.state_name, "Done");
    assert!(now.completed_at.is_some());

    // core.story.update: what's given changes, the rest stays.
    let update = json!({
        "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
        "metadata": { "key": "t", "name": "T" },
        "spec": { "steps": [{ "id": "u", "type": "core.story.update",
            "with": { "story_id": story.id, "title": "SSO for everyone", "estimate": 3 } }],
            "outputs": { "title": "{{ steps.u.output.title }}", "estimate": "{{ steps.u.output.estimate }}",
                         "state": "{{ steps.u.output.stateName }}" } },
    });
    let (status, out, error) = h.run(h.root, update, json!({}), json!({})).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        out,
        json!({ "title": "SSO for everyone", "estimate": 3, "state": "Done" })
    );
}

#[tokio::test]
async fn an_agent_devices_inventory_becomes_its_asset() {
    let Some((_db, h)) = harness("hidden_agent_inventory").await else {
        return;
    };
    let device = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint, identity_key_hash) \
         VALUES ($1, $2, 'active', 'web-01', 'linux', '\\x00', 'kem', '\\x00')",
    )
    .bind(device)
    .bind(h.root)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let workflow = shipped("agent-inventory", "sync-device-inventory");
    let trigger = json!({ "type": "agent.inventory_changed", "org_id": h.root, "subject_id": device,
                          "payload": { "deviceId": device } });
    // No inventory yet: nothing to sync.
    let (status, out, error) = h
        .run(
            h.root,
            workflow.clone(),
            trigger.clone(),
            json!({ "deviceId": device }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["outcome"], "no_inventory", "{out}");

    let inventory = json!({
        "version": 1, "role": "server", "hostname": "web-01",
        "os": { "family": "linux", "name": "Debian 13", "arch": "x86_64" },
        "hardware": { "serial": "SN-HIDDEN-1" },
        "network": [{ "name": "eth0", "mac": "00-1B-2C-3D-4E-5F", "addresses": ["10.0.0.5"] },
                    { "name": "wlan0", "mac": "da:a1:19:00:00:01", "addresses": [] }],
    });
    sqlx::query(
        "INSERT INTO agent_inventory (device_id, org_id, data, hash, collected_at) VALUES ($1, $2, $3, '\\x01', now())",
    )
    .bind(device)
    .bind(h.root)
    .bind(&inventory)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let (status, out, error) = h
        .run(
            h.root,
            workflow.clone(),
            trigger.clone(),
            json!({ "deviceId": device }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["outcome"], "created", "{out}");
    let asset: Option<Uuid> =
        sqlx::query_scalar("SELECT asset_id FROM agent_devices WHERE id = $1")
            .bind(device)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(out["asset_id"], json!(asset.unwrap()));
    // Its real MAC (not the randomised one) now recognises the asset, for
    // network discovery (ADR-158).
    let macs: Vec<(String, String)> = sqlx::query_as(
        "SELECT value, source FROM cmdb_asset_identifiers WHERE asset_id = $1 AND kind = 'mac'",
    )
    .bind(asset.unwrap())
    .fetch_all(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        macs,
        vec![("00:1b:2c:3d:4e:5f".to_owned(), "huxley_agent".to_owned())]
    );
    let (status, out, _) = h
        .run(h.root, workflow, trigger, json!({ "deviceId": device }))
        .await;
    assert_eq!(status, RunStatus::Succeeded);
    assert_eq!(out["outcome"], "unchanged", "{out}");

    // A device of another organization, not below the run's: not found.
    let other = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(other)
    .bind(h.root)
    .bind(unique("client"))
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let step = json!({
        "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
        "metadata": { "key": "t", "name": "T" },
        "spec": { "steps": [{ "id": "s", "type": "core.agent.sync_inventory",
            "with": { "device_id": device } }] },
    });
    let (status, _, error) = h.run(other, step, json!({}), json!({})).await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "not_found");
}
