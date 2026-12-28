//! The Huxley Agent's workflow steps: `core.agent.run_script` waits for
//! the devices (here, reports a device would make through the gateway),
//! only devices in the run's organization can be targeted, and the read
//! steps see the run's organization and below.

use std::time::{Duration, Instant};

use base64::Engine as _;
use huxley_agent_crypto::approval::{Approval, ApproverPqKey, Check, digest};
use huxley_agent_crypto::webauthn::testing::{SoftPasskey, UP_UV};
use huxley_agent_crypto::{DeviceKemKey, SignatureSuite, SigningKey};
use huxley_agent_gateway::{approvals, ca, dispatch, policy, registry, tasks};
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const RP: &str = "huxley.example.com";
const ORIGIN: &str = "https://huxley.example.com";

struct World {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    provider: Uuid,
    other_client: Uuid,
    device: Uuid,
    other_device: Uuid,
    script_key: String,
    /// A script whose approved version declares the secret `api_key`.
    secret_script_key: String,
    /// Someone with no roles (the approver).
    nobody: Uuid,
    /// The approver's keys, to approve more versions.
    passkey: SoftPasskey,
    pq: ApproverPqKey,
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

#[allow(clippy::too_many_lines)] // the whole trust chain a run needs
async fn world() -> Option<World> {
    let db = isolated("agent_steps").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let check = Check {
        rp_id: RP,
        origins: &[ORIGIN],
        user_verification: true,
        require_post_quantum: true,
    };
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(&mut tx, &ctx, root, huxley_orgs::OrgKind::Provider, "MSP")
        .await
        .unwrap()
        .id;
    let other_client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        "Other",
    )
    .await
    .unwrap()
    .id;
    let user = huxley_auth::create_user(
        &mut tx,
        &ctx,
        "approver@example.com",
        "Approver",
        "correct horse battery staple 1",
    )
    .await
    .unwrap()
    .id;
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
    // Committed: the dispatch key is encrypted under the provider's data
    // key, made in a transaction of its own.
    tx.commit().await.unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();

    // An approver and an approved script.
    let passkey = SoftPasskey::new();
    let (pq, seed) = ApproverPqKey::generate().unwrap();
    let nonce = approvals::begin_enrolment(&mut tx, provider, approvals::Who::User(user))
        .await
        .unwrap();
    let statement = serde_json::to_vec(&json!({
        "kind": "approver-enrolment", "orgId": provider, "userId": user, "nonce": nonce, "mlDsa87": pq.public(),
    })).unwrap();
    let credential = passkey.credential();
    approvals::finish_enrolment(
        &mut tx,
        &ctx,
        approvals::Enrolment {
            org_id: provider,
            who: approvals::Who::User(user),
            name: "Approver",
            passkey: credential.clone(),
            approval: &Approval {
                statement: b64(&statement),
                assertion: passkey.assert(RP, ORIGIN, &digest(&statement), UP_UV),
                ml_dsa_87: Some(pq.sign(&statement).unwrap()),
            },
            wrapped_seed: huxley_agent_crypto::wrap::wrap(
                &[1; 32],
                huxley_agent_crypto::wrap::Purpose::ApproverKey,
                &credential.credential_id,
                &seed[..],
            )
            .unwrap(),
        },
        &check,
    )
    .await
    .unwrap();
    let script = Uuid::now_v7();
    let script_key = "disk-check".to_owned();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, $3, 'Disk check', 'python', '', '{}', 1)")
        .bind(script).bind(provider).bind(&script_key).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters) VALUES ($1, 1, $2, 'print(1)', '{\"type\":\"object\"}')")
        .bind(script).bind(provider).execute(&mut *tx).await.unwrap();
    let target = approvals::script_version(&mut tx, script, 1).await.unwrap();
    approvals::approve_script(
        &mut tx,
        &ctx,
        script,
        1,
        approvals::Who::User(user),
        &Approval {
            statement: b64(&target.bytes),
            assertion: passkey.assert(RP, ORIGIN, &digest(&target.bytes), UP_UV),
            ml_dsa_87: Some(pq.sign(&target.bytes).unwrap()),
        },
        &check,
    )
    .await
    .unwrap();
    // A second script, whose version declares a secret slot.
    let secret_script = Uuid::now_v7();
    let secret_script_key = "backup-check".to_owned();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, $3, 'Backup check', 'python', '', '{}', 1)")
        .bind(secret_script).bind(provider).bind(&secret_script_key).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters, secrets) VALUES ($1, 1, $2, 'print(2)', '{\"type\":\"object\"}', '[{\"name\":\"api_key\"}]')")
        .bind(secret_script).bind(provider).execute(&mut *tx).await.unwrap();
    let target = approvals::script_version(&mut tx, secret_script, 1)
        .await
        .unwrap();
    assert_eq!(target.statement.secrets, vec!["api_key".to_owned()]);
    approvals::approve_script(
        &mut tx,
        &ctx,
        secret_script,
        1,
        approvals::Who::User(user),
        &Approval {
            statement: b64(&target.bytes),
            assertion: passkey.assert(RP, ORIGIN, &digest(&target.bytes), UP_UV),
            ml_dsa_87: Some(pq.sign(&target.bytes).unwrap()),
        },
        &check,
    )
    .await
    .unwrap();

    // The root signs a policy listing the dispatch key and the approver.
    let root_key = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    policy::register_root(
        &mut tx,
        &ctx,
        provider,
        &root_key.public().to_text(),
        "offline",
    )
    .await
    .unwrap();
    dispatch::ensure_key(&mut tx, &crypto, &ctx, provider)
        .await
        .unwrap();
    let draft = policy::draft(&mut tx, provider, RP, vec![ORIGIN.into()], None)
        .await
        .unwrap();
    policy::upload_policy(&mut tx, &ctx, provider, &draft.sign(&[&root_key]).unwrap())
        .await
        .unwrap();

    // A device of the provider, and one of another client, active and
    // installed to allow scripts.
    let device = device_in(&mut tx, &ctx, provider, "pc-1").await;
    let other_device = device_in(&mut tx, &ctx, other_client, "other-pc").await;
    tx.commit().await.unwrap();
    let engine = Engine::new(pools.app.clone(), crypto);
    Some(World {
        _db: db,
        pools,
        engine,
        provider,
        other_client,
        device,
        other_device,
        script_key,
        secret_script_key,
        nobody: user,
        passkey,
        pq,
    })
}

/// An active device in `org` whose installed ceiling allows scripts.
async fn device_in(
    tx: &mut sqlx::PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    hostname: &str,
) -> Uuid {
    let (_, secret) = registry::create_token(
        &mut *tx,
        ctx,
        org,
        &registry::NewToken {
            name: "t".into(),
            expires_in: time::Duration::hours(1),
            max_uses: 1,
            auto_approve_max: None,
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let enrolled = registry::enroll(
        &mut *tx,
        &registry::EnrollInput {
            token: secret,
            csr_pem: csr,
            kem_public: DeviceKemKey::generate()
                .unwrap()
                .public()
                .unwrap()
                .to_bytes(),
            hostname: hostname.into(),
            os: "linux".into(),
            hardware: [("board".to_owned(), Uuid::now_v7().to_string())].into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    registry::approve_device(&mut *tx, ctx, enrolled.device_id)
        .await
        .unwrap();
    sqlx::query("UPDATE agent_devices SET ceiling = 'scripts' WHERE id = $1")
        .bind(enrolled.device_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    enrolled.device_id
}

impl World {
    async fn start(&self, org: Uuid, steps: &str, outputs: &str) -> Uuid {
        self.start_as(org, steps, outputs, None).await
    }

    async fn start_as(&self, org: Uuid, steps: &str, outputs: &str, actor: Option<Uuid>) -> Uuid {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: agent, name: Agent }}\nspec:\n  steps:\n{steps}\n  outputs:\n{outputs}\n"
        );
        let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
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
        id
    }

    async fn run(&self, id: Uuid) -> (RunStatus, Option<Json>, Option<Json>) {
        sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pools.owner)
            .await
            .unwrap()
    }

    async fn until(&self, what: &str, secs: u64, mut done: impl AsyncFnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !done().await {
            assert!(Instant::now() < deadline, "{what} didn't happen");
            self.engine.drain("test", 20).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn identity(&self) -> registry::DeviceIdentity {
        registry::DeviceIdentity {
            id: self.device,
            org_id: self.provider,
            provider_org_id: Some(self.provider),
            identity_key_hash: Vec::new(),
            cert_expires_at: None,
        }
    }
}

#[tokio::test]
async fn run_script_waits_for_the_device_and_returns_its_output() {
    let Some(w) = world().await else { return };
    let steps = format!(
        "    - id: devices\n      type: core.agent.list_devices\n      with: {{ status: active }}\n    - id: run\n      type: core.agent.run_script\n      with:\n        script: {}\n        devices: [\"{}\"]\n",
        w.script_key, w.device
    );
    let id = w.start(w.provider, &steps, "    found: \"{{ steps.devices.output.devices | length }}\"\n    ok: \"{{ steps.run.output.allSucceeded }}\"\n    out: \"{{ steps.run.output.tasks[0].stdout }}\"").await;

    // The step queues one task and waits.
    let identity = w.identity();
    let mut delivered = None;
    w.until("the task is queued", 10, async || {
        let mut tx = begin_scoped(&w.pools.app, &OrgScope::Orgs(vec![w.provider]))
            .await
            .unwrap();
        let next = tasks::next_task(&mut tx, &identity).await.unwrap();
        tx.commit().await.unwrap();
        if next.is_some() {
            delivered = next;
        }
        delivered.is_some()
    })
    .await;
    let task: Json = serde_json::from_str(&delivered.unwrap()).unwrap();
    assert!(task["envelope"].is_object());
    assert_eq!(w.run(id).await.0, RunStatus::Running);

    // The device accepts it, runs it, and reports.
    let task_id: Uuid = sqlx::query_scalar("SELECT id FROM agent_tasks WHERE run_id = $1")
        .bind(id)
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
    for (status, stdout) in [
        ("accepted", ""),
        ("running", ""),
        ("succeeded", "disk ok\n"),
    ] {
        let mut tx = begin_scoped(&w.pools.app, &OrgScope::Orgs(vec![w.provider]))
            .await
            .unwrap();
        tasks::report(
            &mut tx,
            &identity,
            &tasks::Report {
                task_id,
                status: status.into(),
                exit_code: (status == "succeeded").then_some(0),
                stdout: stdout.as_bytes().to_vec(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    // The step looks again within its poll interval and finishes the run.
    w.until("the run finishes", 30, async || {
        matches!(w.run(id).await.0, RunStatus::Succeeded | RunStatus::Failed)
    })
    .await;
    let (status, outputs, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let outputs = outputs.unwrap();
    assert_eq!(
        outputs["found"],
        json!(2),
        "the provider sees its clients' devices too"
    );
    assert_eq!(outputs["ok"], json!(true));
    assert_eq!(outputs["out"], json!("disk ok\n"));
    // Retrying the step's job doesn't make another task.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_tasks WHERE run_id = $1")
        .bind(id)
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
    assert_eq!(count, 1);
    // The device's report was announced for triggers.
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM events_outbox WHERE event_type = 'agent.task_finished' AND subject_id = $1")
        .bind(task_id).fetch_one(&w.pools.owner).await.unwrap();
    assert_eq!(events, 1);
}

#[tokio::test]
async fn a_run_cant_reach_devices_outside_its_organization() {
    let Some(w) = world().await else { return };
    // A workflow in another client names the provider's device.
    let steps = format!(
        "    - id: run\n      type: core.agent.run_script\n      with:\n        script: {}\n        devices: [\"{}\"]\n",
        w.script_key, w.device
    );
    let id = w.start(w.other_client, &steps, "    x: \"1\"").await;
    w.until("the run fails", 10, async || {
        matches!(w.run(id).await.0, RunStatus::Succeeded | RunStatus::Failed)
    })
    .await;
    let (status, _, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Failed);
    assert!(
        error
            .unwrap()
            .to_string()
            .contains("isn't in this organization")
    );
    // And it sees only its own device.
    let id = w
        .start(
            w.other_client,
            "    - id: devices\n      type: core.agent.list_devices\n",
            "    found: \"{{ steps.devices.output.devices | length }}\"",
        )
        .await;
    w.until("the list", 10, async || {
        matches!(w.run(id).await.0, RunStatus::Succeeded | RunStatus::Failed)
    })
    .await;
    assert_eq!(
        w.run(id).await.1.unwrap()["found"],
        json!(1),
        "only its own device"
    );
}

#[tokio::test]
async fn a_standing_approval_lets_a_workflow_version_reach_several_clients() {
    let Some(w) = world().await else { return };
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    // A published workflow that runs the script on both clients' devices.
    let document = serde_json::to_value(
        huxley_hwf::parse_yaml(&format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: fleet, name: Fleet }}\nspec:\n  steps:\n    - id: run\n      type: core.agent.run_script\n      with:\n        script: {}\n        devices: [\"{}\", \"{}\"]\n        wait: false\n",
            w.script_key, w.device, w.other_device
        ))
        .unwrap(),
    )
    .unwrap();
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let workflow = huxley_workflows::create(&mut tx, &ctx, &expr, w.provider, document)
        .await
        .unwrap()
        .summary
        .id;
    huxley_workflows::publish(&mut tx, &ctx, &expr, workflow, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let start = || async {
        let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
        let id = w
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: w.provider,
                    workflow_id: Some(workflow),
                    version: Some(1),
                    document: None,
                    trigger_type: "schedule".into(),
                    trigger: json!({}),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    };
    let finished =
        async |id: Uuid| matches!(w.run(id).await.0, RunStatus::Succeeded | RunStatus::Failed);

    // Two clients and no person to confirm: refused.
    let id = start().await;
    w.until("the refusal", 10, async || finished(id).await)
        .await;
    let (status, _, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("standing approval"));

    // A standing approval of this version for 2 devices and 2 clients (the
    // passkey flow is tested in the API): the run goes ahead.
    sqlx::query(
        "INSERT INTO agent_standing_approvals (id, org_id, workflow_id, workflow_version, max_devices, \
             max_clients, statement, assertion, expires_at) \
         VALUES ($1, $2, $3, 1, 2, 2, 'x', '{}', now() + interval '1 day')",
    )
    .bind(Uuid::now_v7())
    .bind(w.provider)
    .bind(workflow)
    .execute(&w.pools.owner)
    .await
    .unwrap();
    let id = start().await;
    w.until("the run", 10, async || finished(id).await).await;
    let (status, outputs, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let _ = outputs;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_tasks WHERE run_id = $1")
        .bind(id)
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
    assert_eq!(count, 2);
    // Within 15 minutes the workflow has used its 2 devices: the next run
    // isn't covered.
    let id = start().await;
    w.until("the refusal", 10, async || finished(id).await)
        .await;
    assert_eq!(w.run(id).await.0, RunStatus::Failed);
}

#[tokio::test]
async fn evidence_covers_the_runs_organization_and_not_others() {
    let Some(w) = world().await else { return };
    // The client's own evidence, from its workflow: its device, and the
    // provider's root and policy above it.
    let id = w
        .start(
            w.other_client,
            "    - id: evidence\n      type: core.agent.get_evidence\n      with: { days: 7 }\n",
            "    devices: \"{{ steps.evidence.output.devices.total }}\"\n    root: \"{{ steps.evidence.output.root.custody }}\"\n    quorum: \"{{ steps.evidence.output.policy.quorum }}\"\n    days: \"{{ steps.evidence.output.periodDays }}\"",
        )
        .await;
    w.until("the evidence", 10, async || {
        matches!(w.run(id).await.0, RunStatus::Succeeded | RunStatus::Failed)
    })
    .await;
    let (status, outputs, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let outputs = outputs.unwrap();
    assert_eq!(outputs["devices"], json!(1));
    assert_eq!(outputs["root"], json!("offline"));
    assert_eq!(outputs["quorum"], json!(1));
    assert_eq!(outputs["days"], json!(7));

    // Another organization's evidence isn't the client's to read.
    let steps = format!(
        "    - id: evidence\n      type: core.agent.get_evidence\n      with: {{ org_id: \"{}\" }}\n",
        w.provider
    );
    let id = w.start(w.other_client, &steps, "    x: \"1\"").await;
    w.until("the refusal", 10, async || {
        matches!(w.run(id).await.0, RunStatus::Succeeded | RunStatus::Failed)
    })
    .await;
    assert_eq!(w.run(id).await.0, RunStatus::Failed);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // three runs: no identity, no permission, then sealed
async fn run_script_fills_secrets_from_the_vault_by_reference_only() {
    let Some(w) = world().await else { return };
    let ctx = RequestContext::system(Via::System);
    let crypto =
        huxley_crypto::Crypto::new(w.pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "vault", true, false)
        .await
        .unwrap();
    let item = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &huxley_vault::ItemInput {
            org_id: w.provider,
            name: "Backup key".into(),
            kind: Some("api_key".into()),
            username: None,
            url: None,
            notes: None,
            tags: None,
            secret: Some("s3cret-wf-value".into()),
            snmp: None,
        },
    )
    .await
    .unwrap()
    .id;
    let admin = huxley_auth::create_user(
        &mut tx,
        &ctx,
        "vault-admin@example.com",
        "Vault admin",
        "correct horse battery staple 2",
    )
    .await
    .unwrap()
    .id;
    huxley_authz::grant_root_owner(&mut tx, &ctx, admin)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let steps = format!(
        "    - id: run\n      type: core.agent.run_script\n      with:\n        script: {}\n        devices: [\"{}\"]\n        secrets: {{ api_key: \"{item}\" }}\n        wait: false\n",
        w.secret_script_key, w.device
    );
    let finished =
        async |id: Uuid| matches!(w.run(id).await.0, RunStatus::Succeeded | RunStatus::Failed);

    // No identity to check: refused.
    let id = w.start(w.provider, &steps, "    x: \"1\"").await;
    w.until("the refusal", 10, async || finished(id).await)
        .await;
    let (status, _, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("identity"));

    // Someone who may not reveal the item: refused.
    let id = w
        .start_as(w.provider, &steps, "    x: \"1\"", Some(w.nobody))
        .await;
    w.until("the refusal", 10, async || finished(id).await)
        .await;
    let (status, _, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("vault:reveal"));

    // Someone who may: queued, sealed, and the value is nowhere in the run.
    let id = w
        .start_as(
            w.provider,
            &steps,
            "    tasks: \"{{ steps.run.output.tasks | length }}\"",
            Some(admin),
        )
        .await;
    w.until("the run", 10, async || finished(id).await).await;
    let (status, outputs, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(outputs.unwrap()["tasks"], json!(1));
    let (task_id, task): (Uuid, Json) =
        sqlx::query_as("SELECT id, task FROM agent_tasks WHERE run_id = $1")
            .bind(id)
            .fetch_one(&w.pools.owner)
            .await
            .unwrap();
    assert!(task["secrets"].is_object(), "sealed secrets ride with it");
    assert!(task["envelope"].is_object());
    let everything: Vec<String> = sqlx::query_scalar(
        "SELECT r::text FROM runs r WHERE r.id = $1 \
         UNION ALL SELECT s::text FROM step_runs s WHERE s.run_id = $1 \
         UNION ALL SELECT t::text FROM agent_tasks t WHERE t.run_id = $1 \
         UNION ALL SELECT e::text FROM audit_events e WHERE e.details->>'taskId' = $2",
    )
    .bind(id)
    .bind(task_id.to_string())
    .fetch_all(&w.pools.owner)
    .await
    .unwrap();
    assert!(everything.len() >= 4, "{everything:?}");
    assert!(everything.iter().all(|t| !t.contains("s3cret-wf-value")));
    let audited: Json = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'agent.task_created' AND details->>'taskId' = $1",
    )
    .bind(task_id.to_string())
    .fetch_one(&w.pools.owner)
    .await
    .unwrap();
    assert_eq!(audited["secrets"]["api_key"], json!(item));

    // Version 2 allows only another item for the slot: the step's item is
    // refused, though the run's identity may reveal it.
    let (script, other_item): (Uuid, Uuid) = (
        sqlx::query_scalar("SELECT id FROM scripts WHERE key = $1")
            .bind(&w.secret_script_key)
            .fetch_one(&w.pools.owner)
            .await
            .unwrap(),
        Uuid::now_v7(),
    );
    let restrict = async |allowed: Json| {
        sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters, secrets) VALUES ($1, 2, $2, 'print(2)', '{\"type\":\"object\"}', $3) \
                     ON CONFLICT (script_id, version) DO UPDATE SET secrets = EXCLUDED.secrets")
            .bind(script).bind(w.provider).bind(json!([{ "name": "api_key", "allowedItems": allowed }]))
            .execute(&w.pools.owner).await.unwrap();
        sqlx::query("UPDATE scripts SET current_version = 2 WHERE id = $1")
            .bind(script)
            .execute(&w.pools.owner)
            .await
            .unwrap();
    };
    restrict(json!([other_item])).await;
    let id = w
        .start_as(w.provider, &steps, "    x: \"1\"", Some(admin))
        .await;
    w.until("the refusal", 10, async || finished(id).await)
        .await;
    let (status, _, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Failed);
    assert!(
        error.as_ref().unwrap().to_string().contains("allows"),
        "{error:?}"
    );

    // Allowing it (a new statement, approved again): queued, and the
    // envelope names the item for the device to check.
    restrict(json!([other_item, item])).await;
    let check = Check {
        rp_id: RP,
        origins: &[ORIGIN],
        user_verification: true,
        require_post_quantum: true,
    };
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let target = approvals::script_version(&mut tx, script, 2).await.unwrap();
    assert_eq!(target.statement.secret_items["api_key"].len(), 2);
    approvals::approve_script(
        &mut tx,
        &ctx,
        script,
        2,
        approvals::Who::User(w.nobody),
        &Approval {
            statement: b64(&target.bytes),
            assertion: w.passkey.assert(RP, ORIGIN, &digest(&target.bytes), UP_UV),
            ml_dsa_87: Some(w.pq.sign(&target.bytes).unwrap()),
        },
        &check,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let id = w
        .start_as(w.provider, &steps, "    x: \"1\"", Some(admin))
        .await;
    w.until("the run", 10, async || finished(id).await).await;
    let (status, _, error) = w.run(id).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let task: Json = sqlx::query_scalar("SELECT task FROM agent_tasks WHERE run_id = $1")
        .bind(id)
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
    let envelope: Json = serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(task["envelope"]["payload"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        envelope["secretItems"],
        json!({ "api_key": item }),
        "{envelope}"
    );
}
