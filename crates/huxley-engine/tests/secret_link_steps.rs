//! `core.secret_link.create` (ADR-148): makes a link the run can send,
//! while the secret and the URL (with its key) stay out of the history.

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, EngineConfig, RunStatus, StartRun};
use huxley_orgs::OrgKind::{Client, Provider};
use serde_json::{Value as Json, json};
use uuid::Uuid;

async fn run(pools: &TestPools, engine: &Engine, org: Uuid, yaml: &str) -> (Uuid, RunStatus) {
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
                inputs: json!({ "password": "Tr0ub4dor&3" }),
                actor_id: None,
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        engine.drain("secret-link-steps", 50).await.unwrap();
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
    - id: link
      type: core.secret_link.create
      with:
        text: "{{ inputs.password }}"
        label: New user
        views: 2
        expires_in: 3d
    - id: say
      type: transform
      output: "Send {{ steps.link.output.url }}"
"#;

#[tokio::test]
async fn a_run_makes_a_link_and_keeps_it_out_of_its_history() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "secret_links"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let provider = huxley_orgs::create(&mut tx, &ctx, root, Provider, &unique("Link MSP"))
        .await
        .unwrap()
        .id;
    let client = huxley_orgs::create(&mut tx, &ctx, provider, Client, &unique("Link client"))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());

    // Without the portal's address there's nowhere for the link to go.
    let engine = Engine::with_config(pools.app.clone(), crypto.clone(), &EngineConfig::default());
    let (_, status) = run(&pools, &engine, client, WORKFLOW).await;
    assert_eq!(status, RunStatus::Failed);

    let engine = Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default())
        .with_portal_url(Some("https://portal.example.test".into()));
    let (id, status) = run(&pools, &engine, client, WORKFLOW).await;
    let error: Option<Json> = sqlx::query_scalar("SELECT error FROM runs WHERE id = $1")
        .bind(id)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");

    let link: (Uuid, String, i32, Option<Uuid>) = sqlx::query_as(
        "SELECT org_id, label, max_views, run_id FROM secret_links WHERE run_id = $1",
    )
    .bind(id)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(link.0, client);
    assert_eq!((link.1.as_str(), link.2), ("New user", 2));

    // Neither the password nor the link's token is anywhere in the run.
    let steps: Vec<(String, Option<Json>, Option<Json>, bool)> = sqlx::query_as(
        "SELECT step_key, input, output, output_tainted FROM step_runs WHERE run_id = $1",
    )
    .bind(id)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    let made = steps.iter().find(|s| s.0 == "link").unwrap();
    assert_eq!(made.2, Some(Json::String(huxley_expr::REDACTED.into())));
    assert!(made.3);
    let everything: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(coalesce(input::text, '') || coalesce(output::text, ''), ''), '') \
           FROM step_runs WHERE run_id = $1",
    )
    .bind(id)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(!everything.contains("Tr0ub4dor"), "{everything}");
    assert!(!everything.contains("hxl_"), "{everything}");
}

const FILE_WORKFLOW: &str = r#"apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: f, name: F }
spec:
  steps:
    - id: link
      type: core.secret_link.create
      with:
        label: Recovery key
        file:
          key: exports/recovery/key.txt
          content: "{{ inputs.password }}"
          encoding: text
          content_type: text/plain
"#;

const EMPTY_WORKFLOW: &str = r"apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: e, name: E }
spec:
  steps:
    - id: link
      type: core.secret_link.create
      with:
        label: Nothing
";

#[tokio::test]
async fn a_run_makes_a_link_for_a_file_from_storage() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "secret_links"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let provider = huxley_orgs::create(&mut tx, &ctx, root, Provider, &unique("File MSP"))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let engine = Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default())
        .with_portal_url(Some("https://portal.example.test".into()));

    // A storage.get output, as it is: the file's name comes from its key.
    let (id, status) = run(&pools, &engine, provider, FILE_WORKFLOW).await;
    let error: Option<Json> = sqlx::query_scalar("SELECT error FROM runs WHERE id = $1")
        .bind(id)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (label, has_file): (String, bool) =
        sqlx::query_as("SELECT label, has_file FROM secret_links WHERE run_id = $1")
            .bind(id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!((label.as_str(), has_file), ("Recovery key", true));
    let everything: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(coalesce(input::text, '') || coalesce(output::text, ''), ''), '') \
           FROM step_runs WHERE run_id = $1",
    )
    .bind(id)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(!everything.contains("Tr0ub4dor"), "{everything}");

    // Neither text nor a file: nothing to send.
    let (id, status) = run(&pools, &engine, provider, EMPTY_WORKFLOW).await;
    assert_eq!(status, RunStatus::Failed);
    let error: Option<Json> = sqlx::query_scalar("SELECT error FROM runs WHERE id = $1")
        .bind(id)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert!(
        error
            .as_ref()
            .is_some_and(|e| e.to_string().contains("text or file")),
        "{error:?}"
    );
}
