//! `core.marketing.add_to_campaign` and `core.marketing.set_member_status`
//! (sc-330): a run adds contacts to a campaign in its organization and
//! records how they responded; campaigns elsewhere aren't reachable.

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, EngineConfig, RunStatus, StartRun};
use huxley_orgs::OrgKind::{Client, Provider};
use serde_json::{Value as Json, json};
use uuid::Uuid;

async fn run(
    pools: &TestPools,
    engine: &Engine,
    org: Uuid,
    yaml: &str,
    inputs: Json,
) -> (Uuid, RunStatus) {
    let document = serde_json::to_value(huxley_hwf::parse_yaml(yaml).unwrap()).unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = engine
        .start_run(
            &mut tx,
            StartRun {
                org_id: org,
                workflow_id: None,
                version: None,
                document: Some(document),
                trigger_type: "manual".into(),
                trigger: json!({}),
                inputs,
                actor_id: None,
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        engine.drain("marketing-steps", 50).await.unwrap();
        let status: RunStatus = sqlx::query_scalar("SELECT status FROM runs WHERE id = $1")
            .bind(id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
        if status.is_finished() {
            return (id, status);
        }
        assert!(Instant::now() < deadline, "run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

const WORKFLOW: &str = r#"apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: t, name: T }
spec:
  steps:
    - id: add
      type: core.marketing.add_to_campaign
      with:
        campaign_id: "{{ inputs.campaign }}"
        contact_ids: "{{ inputs.contacts }}"
        status: registered
    - id: attended
      type: core.marketing.set_member_status
      with:
        campaign_id: "{{ inputs.campaign }}"
        contact_ids: "{{ inputs.first }}"
        status: attended
        note: Came to the webinar
"#;

#[tokio::test]
async fn a_run_adds_members_and_sets_their_status() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "marketing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let provider = huxley_orgs::create(&mut tx, &ctx, root, Provider, &unique("Step MSP"))
        .await
        .unwrap()
        .id;
    let other = huxley_orgs::create(&mut tx, &ctx, root, Provider, &unique("Other MSP"))
        .await
        .unwrap()
        .id;
    let client = huxley_orgs::create(&mut tx, &ctx, provider, Client, &unique("Step client"))
        .await
        .unwrap()
        .id;
    let mut contacts = Vec::new();
    for name in ["Ada", "Bob"] {
        let input: huxley_crm::contacts::ContactInput =
            serde_json::from_value(json!({ "firstName": name, "lastName": "Step" })).unwrap();
        contacts.push(
            huxley_crm::contacts::create(&mut tx, &ctx, client, &input)
                .await
                .unwrap()
                .id,
        );
    }
    let campaign_input: huxley_marketing::campaigns::CampaignInput =
        serde_json::from_value(json!({ "name": unique("Webinar"), "kind": "webinar" })).unwrap();
    let campaign = huxley_marketing::campaigns::create(&mut tx, &ctx, provider, &campaign_input)
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let engine = Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default());

    let inputs = json!({ "campaign": campaign, "contacts": contacts, "first": contacts[0] });
    let (id, status) = run(&pools, &engine, provider, WORKFLOW, inputs.clone()).await;
    let error: Option<Json> = sqlx::query_scalar("SELECT error FROM runs WHERE id = $1")
        .bind(id)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let out: Json =
        sqlx::query_scalar("SELECT output FROM step_runs WHERE run_id = $1 AND step_key = 'add'")
            .bind(id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(out, json!({ "added": 2, "already": 0, "changed": 2 }));
    let members: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
        "SELECT contact_id, status, note FROM marketing_campaign_members WHERE campaign_id = $1",
    )
    .bind(campaign)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(members.len(), 2);
    for (contact, status, note) in &members {
        if *contact == contacts[0] {
            assert_eq!(status, "attended");
            assert_eq!(note.as_deref(), Some("Came to the webinar"));
        } else {
            assert_eq!(status, "registered");
        }
    }

    // A run elsewhere can't reach the campaign.
    let (_, status) = run(&pools, &engine, other, WORKFLOW, inputs).await;
    assert_eq!(status, RunStatus::Failed);
}
